//! Folders in the format of rclone crypt, as far as one can tell without rclone. What rclone says is in `rclone.rs`.
#![allow(clippy::unwrap_used)]

use std::{collections::BTreeSet, sync::LazyLock};

use futures_util::{StreamExt, TryStreamExt};
use mountli_storage::{Entry, Error, Expect, Progress, Provider, Result, Secrets, Source, Storage, Target};
use mountli_testserver::{Fault, KNOWN_PASSWORD, TestServer, password};

static PASSWORD: LazyLock<String> = LazyLock::new(password);

const PLAIN_FOLDERS: &[(&str, &str)] = &[("vaultFolders", "off")];
const PLAIN: &[(&str, &str)] = &[("vaultNames", "off")];
const TURNED: &[(&str, &str)] = &[("vaultNames", "obfuscate")];
const WAYS: [&[(&str, &str)]; 5] =
    [&[], PLAIN_FOLDERS, PLAIN, &[("vaultNames", "off"), ("vaultSuffix", "none")], TURNED];

fn open_with(server: &TestServer, password: &str, second: &str, options: &[(&str, &str)]) -> Storage {
    let address = server.address();
    let all = [options, &[("address", &address), ("vault", "rclone")]].concat();
    let mut secrets = Secrets::default();
    secrets.0.insert("vault".to_owned(), password.to_owned());
    secrets.0.insert("vaultSalt".to_owned(), second.to_owned());
    Storage::new(&Target::new(Provider::WebDav, &all), &secrets).unwrap()
}

fn open(server: &TestServer) -> Storage {
    open_with(server, &PASSWORD, "", &[])
}

fn empty() -> (TestServer, Storage) {
    let server = TestServer::empty().unwrap();
    let storage = open(&server);
    (server, storage)
}

async fn put(storage: &Storage, path: &str, expect: &Expect, content: impl Into<Vec<u8>>) -> Result<Entry> {
    storage.replace(path, expect, &Source::bytes(content.into()), &Progress::default()).await
}

async fn get(storage: &Storage, path: &str) -> Result<Vec<u8>> {
    let entry = storage.look(path, false).await?;
    Ok(storage.open(path, entry.size, entry.mark).read(0..entry.size).await?.to_vec())
}

async fn names(storage: &Storage, folder: &str) -> Vec<String> {
    let mut names: Vec<_> = storage.list(folder).await.unwrap().into_iter().map(|entry| entry.name).collect();
    names.sort();
    names
}

fn all(server: &TestServer) -> BTreeSet<String> {
    server.control.all().into_keys().collect()
}

/// What this adds on the server.
async fn new<T>(server: &TestServer, work: impl Future<Output = Result<T>>) -> String {
    let before = all(server);
    work.await.unwrap();
    let all = all(server);
    let mut new = all.difference(&before);
    let found = new.next().unwrap().clone();
    assert_eq!(new.next(), None);
    found
}

#[tokio::test]
async fn a_new_folder_is_used_and_the_server_learns_nothing() {
    let (server, storage) = empty();
    storage.create_vault().await.unwrap();
    assert_eq!(all(&server), BTreeSet::new(), "nothing marks such a folder");
    storage.create_folder("/Notes").await.unwrap();
    storage.create_folder("/Notes/Deep").await.unwrap();
    for (path, size) in [("/a.txt", 0), ("/Notes/b.txt", 65_536), ("/Notes/Deep/Grüsse 🏔️.txt", 70_000)] {
        let content = vec![b'x'; size];
        let entry = put(&storage, path, &Expect::Absent, content.clone()).await.unwrap();
        assert_eq!((entry.size, path.ends_with(&entry.name)), (size as u64, true));
        assert!(get(&storage, path).await.unwrap() == content);
    }
    for (path, content) in server.control.all() {
        let text = String::from_utf8_lossy(content.as_deref().unwrap_or_default()).into_owned();
        for plain in ["Notes", "Deep", "a.txt", "b.txt", "sse", "xxxx", &PASSWORD] {
            assert!(!path.contains(plain) && !text.contains(plain), "{path}");
        }
    }
    // Another device that has the password.
    let other = open(&server);
    assert_eq!(names(&other, "/").await, ["Notes", "a.txt"]);
    assert_eq!(names(&other, "/Notes").await, ["Deep", "b.txt"]);
    assert_eq!(other.list("/Notes/Deep").await.unwrap()[0].size, 70_000);
    assert!(get(&other, "/Notes/Deep/Grüsse 🏔️.txt").await.unwrap() == vec![b'x'; 70_000]);
    assert_eq!(other.test().await, Ok(()));
    assert_eq!(other.create_vault().await, Err(Error::Exists));
}

#[tokio::test]
async fn the_finished_key_opens_it_without_the_passwords() {
    let (server, storage) = empty();
    put(&storage, "/Letter.txt", &Expect::Absent, "hello").await.unwrap();
    let key = storage.vault_key().await.unwrap().unwrap();
    let with = |key: &str| {
        let target = Target::new(Provider::WebDav, &[("address", &server.address()), ("vault", "rclone")]);
        Storage::new(&target, &Secrets([("vaultKey".to_owned(), key.to_owned())].into())).unwrap()
    };
    assert_eq!(get(&with(&key), "/Letter.txt").await.unwrap(), b"hello");
    let other = format!("{}{}", if key.starts_with('A') { "B" } else { "A" }, &key[1..]);
    for wrong in [other.replace(&key[40..60], &key[60..80]).as_str(), "AAAA"] {
        assert_eq!(with(wrong).list("/").await.map(|all| all.len()), Err(Error::Password), "{wrong}");
    }
}

#[tokio::test]
async fn a_wrong_password_neither_shows_nor_changes_anything() {
    for options in WAYS {
        let server = TestServer::empty().unwrap();
        let storage = open_with(&server, &PASSWORD, "second", options);
        storage.create_folder("/Notes").await.unwrap();
        storage.create_folder("/Notes/Deep").await.unwrap();
        put(&storage, "/Notes/empty.txt", &Expect::Absent, "").await.unwrap();
        put(&storage, "/Notes/Deep/a.txt", &Expect::Absent, "text").await.unwrap();
        let before = server.control.all();
        let another = password();
        let wrong = [(&*another, "second"), (&*PASSWORD, "other"), (&*PASSWORD, ""), ("second", &*PASSWORD)];
        // How the keys are made does not depend on the settings.
        for (one, two) in wrong.into_iter().take(if options.is_empty() { 4 } else { 1 }) {
            let fresh = || open_with(&server, one, two, options);
            let same = fresh();
            for storage in [&fresh, &|| same.clone()] as [&dyn Fn() -> Storage; 2] {
                assert_eq!(storage().test().await, Err(Error::Password), "{options:?}");
                assert_eq!(storage().list("/").await, Err(Error::Password));
                assert_eq!(storage().create_vault().await, Err(Error::Password));
                assert_eq!(storage().look("/Notes", true).await, Err(Error::Password));
                assert_eq!(storage().create_folder("/New").await, Err(Error::Password));
                assert_eq!(put(&storage(), "/new.txt", &Expect::Absent, "x").await, Err(Error::Password));
                assert_eq!(storage().delete_folder("/Notes").await, Err(Error::Password));
                assert_eq!(storage().delete_file("/Notes/Deep/a.txt", None).await, Err(Error::Password));
                assert_eq!(storage().rename("/Notes", "/Other", true).await, Err(Error::Password));
            }
            let text = format!("{:?} {:?}", fresh(), fresh().list("/").await);
            assert!(!text.contains(one) && (two.is_empty() || !text.contains(two)));
        }
        assert_eq!(server.control.all(), before);
        assert_eq!(get(&open_with(&server, &PASSWORD, "second", options), "/Notes/Deep/a.txt").await.unwrap(), b"text");
        // The password got lost. Nobody may see encrypted names instead.
        assert_eq!(open_with(&server, &PASSWORD[..0], "second", options).list("/").await, Err(Error::Password));
    }
}

#[tokio::test]
async fn a_folder_that_proves_nothing_is_called_so() {
    for options in WAYS {
        let server = TestServer::empty().unwrap();
        let address = server.address();
        let all = [options, &[("address", &address), ("folder", "/New folder"), ("vault", "rclone")]].concat();
        let mut secrets = Secrets::default();
        secrets.0.insert("vault".to_owned(), PASSWORD.clone());
        let storage = Storage::new(&Target::new(Provider::WebDav, &all), &secrets).unwrap();
        let nothing = Err(Error::NoVault { empty: true });
        assert_eq!(storage.test().await, nothing);
        storage.create_vault().await.unwrap();
        assert_eq!(storage.test().await, nothing, "still empty");
        assert_eq!(storage.list("/").await, Ok(Vec::new()), "but nothing is wrong with it");
        // Once more does no harm.
        storage.create_vault().await.unwrap();
        // What systems leave behind does not count.
        for name in [".DS_Store", "._Notes", "Thumbs.db", "desktop.ini"] {
            server.control.write(&format!("/New folder/{name}"), "x");
        }
        assert_eq!(storage.test().await, nothing, "{options:?}");
        put(&storage, "/a.txt", &Expect::Absent, "text").await.unwrap();
        assert_eq!(storage.test().await, Ok(()), "{options:?}");
    }
}

#[tokio::test]
async fn files_that_nobody_has_encrypted_are_not_hidden_in_silence() {
    for options in WAYS {
        let server = TestServer::empty().unwrap();
        for name in ["Letter.txt", "Plan.pdf", "tiny"] {
            server.control.write(&format!("/{name}"), name.repeat(40));
        }
        let storage = open_with(&server, &PASSWORD, "", options);
        assert!(matches!(storage.test().await, Err(Error::Vault(_))), "{options:?}");
        assert!(matches!(storage.list("/").await, Err(Error::Vault(_))));
        assert!(matches!(put(&storage, "/a.txt", &Expect::Absent, "x").await, Err(Error::Vault(_))));
        assert_eq!(storage.create_vault().await, Err(Error::NoVault { empty: false }));
        assert_eq!(all(&server).len(), 3);
    }
    // Somebody has told Mountli that the names are not encrypted, but they are.
    let (server, storage) = empty();
    put(&storage, "/a.txt", &Expect::Absent, "text").await.unwrap();
    assert!(matches!(open_with(&server, &PASSWORD, "", PLAIN).list("/").await, Err(Error::Vault(_))));
}

#[tokio::test]
async fn a_format_that_mountli_does_not_know_is_refused() {
    let server = TestServer::empty().unwrap();
    for (name, value) in [("vault", "other"), ("vaultNames", "other"), ("vaultEncoding", "base32768")] {
        let mut target = Target::new(Provider::WebDav, &[("address", &server.address()), ("vault", "rclone")]);
        target.options.insert(name.to_owned(), value.to_owned());
        assert!(matches!(Storage::new(&target, &Secrets::default()), Err(Error::Vault(_))), "{name}");
    }
}

#[tokio::test]
async fn damage_is_an_error_and_never_wrong_bytes() {
    let (server, storage) = empty();
    let content: Vec<u8> = (0..200_000_u32).map(|at| at as u8).collect();
    let file = new(&server, put(&storage, "/a.bin", &Expect::Absent, content.clone())).await;
    put(&storage, "/b.bin", &Expect::Absent, "fine").await.unwrap();
    let good = server.control.read(&file).unwrap();
    let (piece, header) = (65_536 + 16, 32);
    for at in [3, header - 1, header, header + piece - 1, header + 2 * piece + 20, good.len() - 1] {
        let mut bad = good.to_vec();
        bad[at] ^= 0x10;
        server.control.write(&file, bad);
        assert_eq!(get(&storage, "/a.bin").await, Err(Error::Damaged), "{at}");
    }
    // A piece that is not touched is still good.
    let mut bad = good.to_vec();
    bad[header + 2 * piece + 20] ^= 1;
    server.control.write(&file, bad);
    let entry = storage.look("/a.bin", false).await.unwrap();
    let mut reader = storage.open("/a.bin", entry.size, entry.mark);
    assert!(reader.read(0..131_072).await.unwrap() == content[..131_072]);
    assert_eq!(reader.read(131_072..131_073).await, Err(Error::Damaged));
    // A file that ends too early, at any place, and a size that no file can have.
    for size in [0, 10, header + 1, header + 16, good.len() - 1] {
        server.control.write(&file, good.slice(..size));
        assert!(storage.look("/a.bin", false).await.unwrap().size > 0);
        assert!(storage.list("/").await.unwrap().iter().all(|entry| entry.size > 0));
        assert_eq!(get(&storage, "/a.bin").await, Err(Error::Damaged), "{size}");
    }
    assert_eq!(names(&storage, "/").await, ["a.bin", "b.bin"]);
    assert_eq!(get(&storage, "/b.bin").await.unwrap(), b"fine");
}

#[tokio::test]
async fn a_transfer_that_stops_does_not_look_like_the_end() {
    let (server, storage) = empty();
    // More than a system holds ready for a program that does not read.
    let content = vec![7; 24 << 20];
    let file = new(&server, put(&storage, "/film.mov", &Expect::Absent, content.clone())).await;
    let entry = storage.look("/film.mov", false).await.unwrap();
    let mut pieces = storage.stream("/film.mov", 0..entry.size, entry.mark.as_ref()).await.unwrap();
    let mut found = pieces.next().await.unwrap().unwrap().to_vec();
    // Exactly between two pieces, the file on the server is shorter than it was.
    let sealed = server.control.read(&file).unwrap();
    server.control.write(&file, sealed.slice(..32 + 10 * 65_552));
    server.control.fall_silent();
    let answer = loop {
        match pieces.next().await {
            Some(Ok(piece)) => found.extend_from_slice(&piece),
            answer => break answer,
        }
    };
    assert!(found.len() < content.len(), "the test has to stop it in the middle");
    assert!(matches!(answer, Some(Err(_))), "{answer:?} after {}", found.len());
}

#[tokio::test]
async fn names_that_cannot_be_read_are_skipped_and_never_deleted() {
    let (server, storage) = empty();
    let folder = new(&server, storage.create_folder("/Notes")).await;
    put(&storage, "/Notes/a.txt", &Expect::Absent, "text").await.unwrap();
    // One of somebody with another password, and one that is not encrypted.
    let (other_server, _) = empty();
    let stranger = open_with(&other_server, &password(), "", &[]);
    let strange = new(&other_server, put(&stranger, "/b.txt", &Expect::Absent, "text")).await;
    for name in [&strange[1..], "Letter.txt"] {
        for at in [folder.clone(), format!("{folder}/{}", folder.trim_start_matches('/'))] {
            let path = format!("{at}/{name}");
            if at != folder {
                storage.create_folder("/Notes/Notes").await.unwrap();
            }
            server.control.write(&path, "x".repeat(100));
            let other = open(&server);
            assert_eq!(names(&other, "/Notes").await.last().unwrap(), "a.txt");
            let before = server.control.all();
            assert_eq!(other.delete_folder("/Notes").await, Err(Error::Changed), "{path}");
            assert_eq!(server.control.all(), before);
            server.control.remove(&path);
        }
    }
    // Files of the system do not count.
    server.control.write(&format!("{folder}/.DS_Store"), "x");
    open(&server).delete_folder("/Notes").await.unwrap();
    assert_eq!(all(&server), BTreeSet::new());
    assert!(matches!(storage.delete_folder("/").await, Err(Error::Refused(_))));
}

#[tokio::test]
async fn a_folder_that_cannot_be_read_does_not_look_empty() {
    let (server, storage) = empty();
    let folder = new(&server, storage.create_folder("/Notes")).await;
    let (other_server, _) = empty();
    let stranger = open_with(&other_server, &password(), "", &[]);
    for name in ["/a.txt", "/b.txt"] {
        let strange = new(&other_server, put(&stranger, name, &Expect::Absent, "text")).await;
        server.control.write(&format!("{folder}{strange}"), other_server.control.read(&strange).unwrap());
    }
    for storage in [&storage, &open(&server)] {
        assert_eq!(names(storage, "/").await, ["Notes"]);
        assert_eq!(storage.list("/Notes").await, Err(Error::Damaged));
    }
}

/// A wrong password opens one name in some millions by accident. In a folder with very many names, that is not enough.
#[tokio::test]
async fn one_name_among_very_many_proves_nothing() {
    let (server, storage) = empty();
    let (other_server, _) = empty();
    let stranger = open_with(&other_server, &password(), "", &[]);
    for number in 0..150 {
        let path = format!("/{number}.txt");
        let strange = new(&other_server, put(&stranger, &path, &Expect::Absent, "text")).await;
        server.control.write(&strange, other_server.control.read(&strange).unwrap());
    }
    assert_eq!(storage.list("/").await, Err(Error::Password));
    let (third_server, own) = empty();
    let one = new(&third_server, put(&own, "/one", &Expect::Absent, "x")).await;
    server.control.write(&one, "its content is not from us".repeat(9));
    assert_eq!(open(&server).list("/").await, Err(Error::Password));
    // The content of a file is never readable by accident.
    server.control.write(&one, third_server.control.read(&one).unwrap());
    assert_eq!(names(&open(&server), "/").await, ["one"]);
}

#[tokio::test]
async fn names_are_taken_as_they_are() {
    let (server, storage) = empty();
    for name in ["/Letter.txt", "/letter.txt", "/Gr\u{fc}sse", "/Gru\u{308}sse", "/report-v2001-02-03-040506-123.txt"] {
        let entry = put(&storage, name, &Expect::Absent, name).await.unwrap();
        assert_eq!(entry.name, name[1..]);
    }
    assert_eq!(names(&open(&server), "/").await.len(), 5);
    assert_eq!(get(&open(&server), "/letter.txt").await.unwrap(), b"/letter.txt");
    assert_eq!(get(&open(&server), "/Gru\u{308}sse").await.unwrap(), "/Gru\u{308}sse".as_bytes());
    storage.rename("/Letter.txt", "/LETTER.txt", false).await.unwrap();
    assert_eq!(storage.rename("/letter.txt", "/LETTER.txt", false).await, Err(Error::Exists));
    assert_eq!(storage.look("/Letter.txt", false).await, Err(Error::Absent));
}

#[tokio::test]
async fn a_name_that_is_too_long_is_refused_with_a_reason() {
    let (server, storage) = empty();
    let (fits, long) = (format!("/{}", "n".repeat(143)), format!("/{}", "n".repeat(144)));
    let entry = put(&storage, &fits, &Expect::Absent, "text").await.unwrap();
    storage.create_folder("/Folder").await.unwrap();
    let before = server.control.all();
    for answer in [
        put(&storage, &long, &Expect::Absent, "x").await.map(drop),
        storage.create_folder(&long).await,
        storage.rename(&fits, &long, false).await,
        storage.rename("/Folder", &long, true).await,
        put(&storage, &format!("/{}", "ü".repeat(72)), &Expect::Absent, "x").await.map(drop),
    ] {
        assert!(matches!(&answer, Err(Error::Refused(why)) if why.contains(" 143 ")), "{answer:?}");
    }
    assert_eq!(server.control.all(), before);
    storage.delete_file(&fits, entry.mark.as_ref()).await.unwrap();
    // One that is there already, from a server that allows more, can be used and renamed.
    let sealed = new(&server, put(&storage, "/a.txt", &Expect::Absent, "text")).await;
    let content = server.control.read(&sealed).unwrap();
    server.control.remove(&sealed);
    let known = "mek27196kepmudlg30jji5fv02v3e0ac0g7a3sab8dg7r7lg7vcvbrfkbo5v0994o8lqmr287f4gh0l5in4cp00tl7ubptboh58u15sd2\
                 u81v6fgbsbrqj4g20sbqtokd6n4qltmc8db4bicb4sq5is3odj78dahgi0fb81un75t5vb3iqh8q80sfr6h1uq69eg71jd351o3t3f3nc\
                 l85rbe188hofialjsm22lon1gtmmu38h314nm72ushq2b0";
    let server = TestServer::empty().unwrap();
    let storage = open_with(&server, &KNOWN_PASSWORD, "", &[]);
    server.control.write(&format!("/{known}"), content);
    let entry = storage.list("/").await.unwrap().remove(0);
    assert_eq!(entry.name, long[1..]);
    put(&storage, &long, &Expect::Same(entry.mark.unwrap()), "new").await.unwrap();
    assert_eq!(get(&storage, &long).await.unwrap(), b"new");
    storage.rename(&long, "/short", false).await.unwrap();
    assert_eq!(names(&storage, "/").await, ["short"]);
}

/// Where only files have encrypted names, a folder of the same name is no obstacle for the server.
#[tokio::test]
async fn a_file_and_a_folder_never_share_a_name() {
    for options in WAYS {
        let server = TestServer::empty().unwrap();
        let storage = open_with(&server, &PASSWORD, "", options);
        put(&storage, "/File", &Expect::Absent, "text").await.unwrap();
        storage.create_folder("/Folder").await.unwrap();
        put(&storage, "/Other", &Expect::Absent, "text").await.unwrap();
        storage.create_folder("/Another").await.unwrap();
        let before = server.control.all();
        assert_eq!(put(&storage, "/Folder", &Expect::Absent, "x").await, Err(Error::Exists), "{options:?}");
        // With the same name on the server, its answer counts, and a WebDAV server does not say what is there.
        if [PLAIN_FOLDERS, PLAIN].contains(&options) {
            assert_eq!(storage.create_folder("/File").await, Err(Error::Exists), "{options:?}");
        }
        assert_eq!(storage.rename("/Other", "/Folder", false).await, Err(Error::Exists), "{options:?}");
        assert_eq!(storage.rename("/Another", "/File", true).await, Err(Error::Exists), "{options:?}");
        assert_eq!(server.control.all(), before);
    }
}

#[tokio::test]
async fn a_version_with_an_old_mark_can_be_read_again() {
    let (server, storage) = empty();
    let file = new(&server, put(&storage, "/a.txt", &Expect::Absent, "one")).await;
    let other = new(&server, put(&storage, "/b.txt", &Expect::Absent, "two")).await;
    assert_eq!(get(&storage, "/a.txt").await.unwrap(), b"one");
    let before = storage.look("/a.txt", false).await.unwrap();
    server.control.write_in_the_same_second(&file, server.control.read(&other).unwrap());
    assert_eq!(storage.look("/a.txt", false).await.unwrap().mark, before.mark, "nobody can see the change");
    // What is remembered of the old version may cost one attempt, but never shows anything wrong.
    assert!(matches!(get(&storage, "/a.txt").await.as_deref(), Err(Error::Damaged) | Ok(b"two")));
    assert_eq!(get(&storage, "/a.txt").await.unwrap(), b"two");
}

/// A server that does not answer has not said that there is nothing.
#[tokio::test]
async fn what_nobody_may_look_at_is_not_absent() {
    let server = TestServer::empty().unwrap();
    let storage = open_with(&server, &PASSWORD, "", PLAIN_FOLDERS);
    put(&storage, "/Letter", &Expect::Absent, "text").await.unwrap();
    for folder in ["/Top", "/Top/Inside"] {
        storage.create_folder(folder).await.unwrap();
    }
    server.control.close("/Top/Inside");
    let before = server.control.all();
    for answer in [
        put(&storage, "/Top/Inside", &Expect::Absent, "x").await.map(drop),
        storage.rename("/Letter", "/Top/Inside", false).await,
        storage.delete_folder("/Top").await,
    ] {
        assert!(!matches!(answer, Ok(()) | Err(Error::Absent)), "{answer:?}");
    }
    assert_eq!(server.control.all(), before);
}

#[tokio::test]
async fn a_folder_moves_with_its_content() {
    for options in WAYS {
        let server = TestServer::empty().unwrap();
        let storage = open_with(&server, &PASSWORD, "", options);
        for folder in ["/One", "/One/Two", "/One/Two/Three", "/Other"] {
            storage.create_folder(folder).await.unwrap();
        }
        put(&storage, "/One/Two/Three/a.txt", &Expect::Absent, "deep").await.unwrap();
        storage.rename("/One/Two", "/Other/New", true).await.unwrap();
        for storage in [&storage, &open_with(&server, &PASSWORD, "", options)] {
            assert_eq!(storage.list("/One").await.unwrap(), []);
            assert_eq!(storage.list("/One/Two/Three").await, Err(Error::Absent));
            assert_eq!(get(storage, "/Other/New/Three/a.txt").await.unwrap(), b"deep");
        }
        assert_eq!(storage.rename("/One", "/Other", true).await, Err(Error::Exists));
        storage.delete_folder("/Other").await.unwrap();
        assert_eq!(names(&storage, "/").await, ["One"]);
        assert_eq!(all(&server).len(), 1);
    }
}

#[tokio::test]
async fn nothing_half_written_is_ever_seen() {
    let (server, storage) = empty();
    let entry = put(&storage, "/a.txt", &Expect::Absent, vec![1; 300_000]).await.unwrap();
    for fault in [Fault::HalfAFile, Fault::Refused(507)] {
        server.control.fail([fault]);
        let same = Expect::Same(entry.mark.clone().unwrap());
        assert!(put(&storage, "/a.txt", &same, vec![2; 300_000]).await.is_err());
        server.control.fail_no_more();
        tokio::time::sleep(std::time::Duration::from_millis(3_100)).await;
        assert_eq!(names(&open(&server), "/").await, ["a.txt"]);
        assert!(get(&open(&server), "/a.txt").await.unwrap() == vec![1; 300_000]);
    }
}

#[tokio::test]
async fn a_part_costs_only_this_part() {
    let (server, storage) = empty();
    let content: Vec<u8> = (0..5_000_000_u32).map(|at| (at >> 3) as u8 ^ at as u8).collect();
    let file = new(&server, put(&storage, "/film.mov", &Expect::Absent, content.clone())).await;
    let entry = storage.look("/film.mov", false).await.unwrap();
    for mark in [entry.mark, None] {
        let mut reader = storage.open("/film.mov", entry.size, mark.clone());
        for start in [4_999_990, 0, 65_535, 65_536, 1_234_567, 3_000_000] {
            let end = (start + 40_000).min(content.len());
            assert!(reader.read(start as u64..end as u64).await.unwrap() == content[start..end], "{start}");
            let part = storage.stream("/film.mov", start as u64..end as u64, mark.as_ref()).await.unwrap();
            let found: Vec<_> = part.try_collect().await.unwrap();
            assert!(found.concat() == content[start..end], "{start}");
        }
    }
    let asked = server.control.asked(&file);
    let longest = asked.iter().map(|range| range.end - range.start).max().unwrap();
    assert!(longest < 1_200_000, "{longest}");
    // Nobody who wants the end gets anything else, apart from the start with the number of the file.
    let other = open(&server);
    let before = asked.len();
    let entry = other.look("/film.mov", false).await.unwrap();
    let part = other.stream("/film.mov", 4_999_990..5_000_000, entry.mark.as_ref()).await.unwrap();
    assert_eq!(part.try_collect::<Vec<_>>().await.unwrap().concat(), content[4_999_990..]);
    let pieces = 5_000_000_u64 / 65_536;
    let end = server.control.read(&file).unwrap().len() as u64;
    assert_eq!(server.control.asked(&file)[before..], [0..32, 32 + pieces * 65_552..end]);
}

/// The server keeps the encrypted files, and every one of them has another number.
#[tokio::test]
async fn an_earlier_version_can_be_read() {
    let server = TestServer::empty().unwrap();
    for folder in ["", "/dav", "/dav/files", "/dav/files/bea"] {
        server.control.create_folder(&format!("/remote.php{folder}"));
    }
    let address = format!("{}/remote.php/dav/files/bea", server.address());
    let target = Target::new(Provider::WebDav, &[("address", &address), ("vault", "rclone")]);
    assert!(target.keeps_versions());
    let mut secrets = Secrets::default();
    secrets.0.insert("vault".to_owned(), PASSWORD.clone());
    let storage = Storage::new(&target, &secrets).unwrap();
    let contents = [vec![b'1'; 5], vec![b'2'; 70_000], Vec::new(), vec![b'3'; 65_536]];
    let mut expect = Expect::Absent;
    for content in &contents {
        expect = Expect::Same(put(&storage, "/a.txt", &expect, content.clone()).await.unwrap().mark.unwrap());
    }
    let found = storage.versions("/a.txt").await.unwrap();
    assert_eq!(found.iter().map(|version| version.size).collect::<Vec<_>>(), [0, 70_000, 5]);
    for (version, content) in found.iter().zip(contents[..3].iter().rev()) {
        let pieces: Vec<_> = storage.version("/a.txt", version).await.unwrap().try_collect().await.unwrap();
        assert!(pieces.concat() == *content, "{}", version.size);
    }
}
