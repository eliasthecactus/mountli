//! Encrypted folders, as far as one can tell without Cryptomator. What the official library says is in `cryptofs.rs`.
#![allow(clippy::unwrap_used)]

use std::{collections::BTreeSet, sync::LazyLock};

use futures_util::TryStreamExt;
use mountli_storage::{Entry, Error, Expect, Progress, Provider, Result, Secrets, Source, Storage, Target};
use mountli_testserver::{Fault, TestServer, password};

static PASSWORD: LazyLock<String> = LazyLock::new(password);

fn open(server: &TestServer, start: &str, password: &str) -> Storage {
    let address = server.address();
    let mut secrets = Secrets::default();
    secrets.0.insert("vault".to_owned(), password.to_owned());
    Storage::new(&Target::new(Provider::WebDav, &[("address", &address), ("folder", start)]), &secrets).unwrap()
}

async fn vault() -> (TestServer, Storage) {
    let server = TestServer::empty().unwrap();
    let storage = open(&server, "", &PASSWORD);
    storage.create_vault().await.unwrap();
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
async fn new<T>(server: &TestServer, work: impl Future<Output = Result<T>>) -> Vec<String> {
    let before = all(server);
    work.await.unwrap();
    all(server).difference(&before).cloned().collect()
}

/// The entry of a new folder, which is the folder on the server with its id in it.
async fn new_folder(server: &TestServer, storage: &Storage, path: &str) -> String {
    let new = new(server, storage.create_folder(path)).await;
    new.iter().find_map(|path| path.strip_suffix("/dir.c9r")).unwrap().to_owned()
}

#[tokio::test]
async fn a_new_vault_is_used_and_the_server_learns_nothing() {
    let (server, storage) = vault().await;
    assert_eq!(storage.list("/").await.unwrap(), []);
    storage.create_folder("/Notes").await.unwrap();
    storage.create_folder("/Notes/Deep").await.unwrap();
    let long = format!("/Notes/Deep/{} end.txt", "long ".repeat(40));
    for (path, size) in [("/a.txt", 0), ("/Notes/b.txt", 32_768), (&long, 70_000)] {
        let content = vec![b'x'; size];
        let entry = put(&storage, path, &Expect::Absent, content.clone()).await.unwrap();
        assert_eq!((entry.size, path.ends_with(&entry.name)), (size as u64, true));
        assert!(get(&storage, path).await.unwrap() == content);
    }
    for (path, content) in server.control.all() {
        let text = String::from_utf8_lossy(content.as_deref().unwrap_or_default()).into_owned();
        for plain in ["Notes", "Deep", "a.txt", "b.txt", "long", "xxxx", &PASSWORD] {
            assert!(!path.contains(plain) && !text.contains(plain), "{path}");
        }
    }
    // Another device that has the password.
    let other = open(&server, "", &PASSWORD);
    assert_eq!(names(&other, "/").await, ["Notes", "a.txt"]);
    assert_eq!(names(&other, "/Notes").await, ["Deep", "b.txt"]);
    assert_eq!(other.list("/Notes/Deep").await.unwrap()[0].size, 70_000);
    assert!(get(&other, &long).await.unwrap() == vec![b'x'; 70_000]);
}

/// An iPhone has too little memory for the password, so the app gives the finished key to the part with the files.
#[tokio::test]
async fn the_finished_key_opens_it_without_the_password() {
    let (server, storage) = vault().await;
    put(&storage, "/Letter.txt", &Expect::Absent, "hello").await.unwrap();
    let key = storage.vault_key().await.unwrap().unwrap();
    let with = |server: &TestServer, key: &str| {
        let target = Target::new(Provider::WebDav, &[("address", &server.address()), ("vault", "cryptomator")]);
        Storage::new(&target, &Secrets([("vaultKey".to_owned(), key.to_owned())].into())).unwrap()
    };
    let phone = with(&server, &key);
    assert_eq!(get(&phone, "/Letter.txt").await.unwrap(), b"hello");
    put(&phone, "/Answer.txt", &Expect::Absent, "hi").await.unwrap();
    assert_eq!(names(&storage, "/").await, ["Answer.txt", "Letter.txt"]);
    // The key of another vault, and something that is none.
    let (other, _) = vault().await;
    for (server, key) in [(&other, key.as_str()), (&server, "AAAA"), (&server, "no key")] {
        assert_eq!(with(server, key).list("/").await, Err(Error::Password));
    }
    assert_eq!(
        Storage::new(&Target::new(Provider::WebDav, &[("address", &server.address())]), &Secrets::default())
            .unwrap()
            .vault_key()
            .await,
        Ok(None)
    );
}

#[tokio::test]
async fn whoever_cannot_open_it_hears_why() {
    let (server, _) = vault().await;
    let wrong = &password();
    let answer = open(&server, "", wrong).list("/").await;
    assert_eq!(answer, Err(Error::Password));
    assert!(!format!("{answer:?} {:?}", open(&server, "", wrong)).contains(wrong.as_str()));
    // The password got lost. Nobody may see encrypted names instead.
    let target = Target::new(Provider::WebDav, &[("address", &server.address()), ("vault", "cryptomator")]);
    let without = Storage::new(&target, &Secrets::default()).unwrap();
    assert_eq!(without.list("/").await, Err(Error::Password));
    assert_eq!(open(&server, "", &PASSWORD).create_vault().await, Err(Error::Exists));
    assert_eq!(open(&server, "", wrong).create_vault().await, Err(Error::Password));

    let control = &server.control;
    let (config, locked) = ("/vault.cryptomator", "/masterkey.cryptomator");
    let (good, key) = (control.read(config).unwrap(), control.read(locked).unwrap());
    let mut text = String::from_utf8(good.to_vec()).unwrap();
    text.replace_range(text.len() - 5..text.len() - 4, if text.as_bytes()[text.len() - 5] == b'A' { "B" } else { "A" });
    control.write(config, text);
    assert!(matches!(open(&server, "", &PASSWORD).list("/").await, Err(Error::Vault(_))));
    control.write(config, good);
    control.remove(locked);
    assert!(matches!(open(&server, "", &PASSWORD).list("/").await, Err(Error::Vault(_))));
    control.write(locked, key);
    control.remove(config);
    assert!(matches!(open(&server, "", &PASSWORD).list("/").await, Err(Error::Vault(_))));
    control.remove(locked);
    assert_eq!(open(&server, "", &PASSWORD).list("/").await, Err(Error::NoVault { empty: false }));
    assert_eq!(open(&server, "", &PASSWORD).create_vault().await, Err(Error::NoVault { empty: false }));
}

#[tokio::test]
async fn a_vault_is_only_created_completely_and_where_nothing_is() {
    let server = TestServer::empty().unwrap();
    assert!(matches!(open(&server, "", &PASSWORD[..5]).create_vault().await, Err(Error::Vault(_))));
    for passes in 0..6 {
        let server = TestServer::empty().unwrap();
        let here = open(&server, "/New folder", &PASSWORD);
        assert_eq!(here.list("/").await, Err(Error::NoVault { empty: true }));
        // Whatever goes wrong, nothing stays that looks like a vault, or that is in the way of another attempt.
        server.control.fail(std::iter::repeat_n(Fault::None, passes).chain([Fault::Refused(507)]));
        assert_eq!(here.create_vault().await, Err(Error::Full), "{passes}");
        server.control.fail_no_more();
        let left: Vec<_> = server.control.all().into_iter().filter(|(_, content)| content.is_some()).collect();
        assert!(left.is_empty(), "{passes}: {left:?}");
        here.create_vault().await.unwrap();
        assert_eq!(here.list("/").await.unwrap(), []);
        put(&here, "/a.txt", &Expect::Absent, "text").await.unwrap();
        assert_eq!(get(&open(&server, "/New folder", &PASSWORD), "/a.txt").await.unwrap(), b"text");
    }
}

#[tokio::test]
async fn damage_is_an_error_and_never_wrong_bytes() {
    let (server, storage) = vault().await;
    let content: Vec<u8> = (0..100_000_u32).map(|at| at as u8).collect();
    let file = new(&server, put(&storage, "/a.bin", &Expect::Absent, content.clone())).await.remove(0);
    put(&storage, "/b.bin", &Expect::Absent, "fine").await.unwrap();
    let good = server.control.read(&file).unwrap();
    let (piece, header) = (32_768 + 28, 68);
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
    assert!(reader.read(0..65_536).await.unwrap() == content[..65_536]);
    assert_eq!(reader.read(65_536..65_537).await, Err(Error::Damaged));
    // Sizes that no file can have do not look like an empty file.
    for size in [0, 10, header + 1, header + 28] {
        server.control.write(&file, good.slice(..size));
        assert!(storage.look("/a.bin", false).await.unwrap().size > 0);
        assert_eq!(get(&storage, "/a.bin").await, Err(Error::Damaged), "{size}");
    }
    assert_eq!(names(&storage, "/").await, ["a.bin", "b.bin"]);
    assert_eq!(get(&storage, "/b.bin").await.unwrap(), b"fine");
}

#[tokio::test]
async fn content_that_is_missing_is_not_an_empty_folder() {
    let (server, storage) = vault().await;
    let entry = new_folder(&server, &storage, "/Notes").await;
    put(&storage, "/Notes/a.txt", &Expect::Absent, "text").await.unwrap();
    for path in all(&server).into_iter().filter(|path| path.len() == 36 && !entry.starts_with(path)) {
        server.control.remove(&path);
    }
    assert_eq!(storage.list("/Notes").await, Err(Error::Damaged));
    assert_eq!(names(&storage, "/").await, ["Notes"]);
    server.control.remove("/d");
    assert_eq!(storage.list("/").await, Err(Error::Damaged));
}

#[tokio::test]
async fn what_cannot_be_shown_is_never_deleted() {
    let (server, storage) = vault().await;
    storage.create_folder("/Notes").await.unwrap();
    let link = new_folder(&server, &storage, "/Notes/Link").await;
    put(&storage, "/Notes/a.txt", &Expect::Absent, "text").await.unwrap();
    server.control.rename(&format!("{link}/dir.c9r"), &format!("{link}/symlink.c9r"));
    let other = open(&server, "", &PASSWORD);
    assert_eq!(names(&other, "/Notes").await, ["a.txt"]);
    assert!(matches!(put(&other, "/Notes/Link", &Expect::Absent, "x").await, Err(Error::Refused(_))));
    assert!(matches!(other.create_folder("/Notes/Link").await, Err(Error::Refused(_))));
    assert!(matches!(other.rename("/Notes/a.txt", "/Notes/Link", false).await, Err(Error::Refused(_))));
    let before = server.control.all();
    assert_eq!(other.delete_folder("/Notes").await, Err(Error::Changed));
    assert_eq!(server.control.all(), before);

    // The same for a copy that some other program made because of a conflict. Files of the system do not count.
    server.control.remove(&link);
    let place = link.rsplit_once('/').unwrap().0;
    server.control.write(&format!("{place}/.DS_Store"), "x");
    server.control.write(&format!("{place}/AAAA (conflict).c9r"), "x");
    assert_eq!(names(&other, "/Notes").await, ["a.txt"]);
    assert_eq!(other.delete_folder("/Notes").await, Err(Error::Changed));
    server.control.remove(&format!("{place}/AAAA (conflict).c9r"));
    other.delete_folder("/Notes").await.unwrap();
    assert_eq!(names(&other, "/").await, Vec::<String>::new());
    assert!(!all(&server).iter().any(|path| path.starts_with(place)));
}

#[tokio::test]
async fn a_folder_moves_without_its_content() {
    let (server, storage) = vault().await;
    for folder in ["/One", "/One/Two", "/One/Two/Three", "/Other"] {
        storage.create_folder(folder).await.unwrap();
    }
    put(&storage, "/One/Two/Three/a.txt", &Expect::Absent, "deep").await.unwrap();
    let before = server.control.changed().len();
    storage.rename("/One/Two", "/Other/New", true).await.unwrap();
    assert_eq!(server.control.changed().len(), before + 1, "{:?}", server.control.changed());
    for storage in [&storage, &open(&server, "", &PASSWORD)] {
        assert_eq!(storage.list("/One").await.unwrap(), []);
        assert_eq!(storage.list("/One/Two/Three").await, Err(Error::Absent));
        assert_eq!(get(storage, "/Other/New/Three/a.txt").await.unwrap(), b"deep");
    }
    assert!(matches!(storage.rename("/Other", "/Other/New/Inside", true).await, Err(Error::Refused(_))));
    assert_eq!(storage.rename("/One", "/Other", true).await, Err(Error::Exists));
}

#[tokio::test]
async fn long_names_work_like_all_others() {
    let (server, storage) = vault().await;
    let empty = all(&server);
    let long = |name: &str| format!("/{} {name}", "a long name ".repeat(18));
    let (one, two) = (long("one"), long("two"));
    let entry = put(&storage, &one, &Expect::Absent, "first").await.unwrap();
    assert_eq!(put(&storage, &one, &Expect::Absent, "x").await, Err(Error::Exists));
    let mark = put(&storage, &one, &Expect::Same(entry.mark.unwrap()), "second").await.unwrap().mark;
    storage.rename(&one, &two, false).await.unwrap();
    assert_eq!(storage.look(&one, false).await, Err(Error::Absent));
    storage.rename(&two, "/short", false).await.unwrap();
    assert_eq!(all(&server).len(), empty.len() + 1, "nothing of the long name is left");
    storage.rename("/short", &one, false).await.unwrap();
    assert_eq!(get(&storage, &one).await.unwrap(), b"second");

    storage.create_folder(&two).await.unwrap();
    storage.create_folder(&two).await.unwrap();
    assert_eq!(storage.rename(&one, &two, false).await, Err(Error::Exists));
    put(&storage, &format!("{two}/a.txt"), &Expect::Absent, "inside").await.unwrap();
    storage.rename(&two, "/Folder", true).await.unwrap();
    assert_eq!(get(&storage, "/Folder/a.txt").await.unwrap(), b"inside");
    let three = long("three");
    storage.rename("/Folder", &three, true).await.unwrap();
    let other = open(&server, "", &PASSWORD);
    assert_eq!(names(&other, "/").await, [&one[1..], &three[1..]]);
    assert_eq!(get(&other, &format!("{three}/a.txt")).await.unwrap(), b"inside");
    for path in all(&server) {
        assert!(path.rsplit('/').next().unwrap().len() <= 220);
    }

    assert_eq!(other.delete_file(&one, None).await, Ok(()));
    assert_eq!(other.delete_file(&one, mark.as_ref()).await, Err(Error::Absent));
    other.delete_folder(&three).await.unwrap();
    assert_eq!(files(&server), 3, "the two files of the vault, and the copy of the first id");
}

fn files(server: &TestServer) -> usize {
    server.control.all().values().flatten().count()
}

#[tokio::test]
async fn an_old_id_never_leads_to_a_place_that_nobody_sees() {
    let (server, storage) = vault().await;
    let other = open(&server, "", &PASSWORD);
    storage.create_folder("/Notes").await.unwrap();
    put(&storage, "/Notes/a.txt", &Expect::Absent, "old").await.unwrap();
    // Somebody else replaces the folder by another one with the same name.
    other.delete_folder("/Notes").await.unwrap();
    other.create_folder("/Notes").await.unwrap();
    assert_eq!(put(&storage, "/Notes/b.txt", &Expect::Absent, "new").await, Err(Error::Absent));
    put(&storage, "/Notes/b.txt", &Expect::Absent, "new").await.unwrap();
    assert_eq!(names(&other, "/Notes").await, ["b.txt"]);
    assert_eq!(names(&storage, "/Notes").await, ["b.txt"]);

    // Somebody else moves it. What is written lands in it, and is not lost, but this place is wrong.
    other.rename("/Notes", "/Moved", true).await.unwrap();
    assert_eq!(put(&storage, "/Notes/c.txt", &Expect::Absent, "new").await, Err(Error::Absent));
    assert_eq!(storage.list("/Notes").await, Err(Error::Absent));
    assert_eq!(storage.delete_file("/Notes/b.txt", None).await, Err(Error::Absent));
    assert_eq!(storage.rename("/Notes/b.txt", "/b.txt", false).await, Err(Error::Absent));
    assert_eq!(names(&storage, "/Moved").await, ["b.txt", "c.txt"]);

    // And then deletes it, but not together with a file that it has not seen.
    assert_eq!(other.delete_folder("/Moved").await, Err(Error::Changed));
    other.delete_folder("/Moved").await.unwrap();
    assert_eq!(put(&storage, "/Moved/d.txt", &Expect::Absent, "new").await, Err(Error::Absent));
    assert_eq!(storage.create_folder("/Moved/Inside").await, Err(Error::Absent));
}

#[tokio::test]
async fn a_move_that_stopped_halfway_is_finished_and_costs_nothing() {
    let (server, storage) = vault().await;
    let from = new_folder(&server, &storage, "/Notes").await;
    put(&storage, "/Notes/a.txt", &Expect::Absent, "text").await.unwrap();
    let to = new_folder(&server, &storage, "/New").await;
    // Without real folders, a storage makes a copy first. Then both names stand for the same folder.
    server.control.write(&format!("{to}/dir.c9r"), server.control.read(&format!("{from}/dir.c9r")).unwrap());
    let other = open(&server, "", &PASSWORD);
    assert_eq!(names(&other, "/").await, ["New", "Notes"]);
    other.delete_folder("/New").await.unwrap();
    assert_eq!(get(&storage, "/Notes/a.txt").await.unwrap(), b"text");

    let to = new_folder(&server, &storage, "/New").await;
    server.control.write(&format!("{to}/dir.c9r"), server.control.read(&format!("{from}/dir.c9r")).unwrap());
    storage.rename("/Notes", "/New", true).await.unwrap();
    assert_eq!(names(&storage, "/").await, ["New"]);
    assert_eq!(get(&storage, "/New/a.txt").await.unwrap(), b"text");
}

#[tokio::test]
async fn an_interrupted_deletion_can_be_repeated() {
    futures_util::future::join_all((0..14).map(interrupted_deletion)).await;
}

async fn interrupted_deletion(passes: usize) {
    let (server, storage) = vault().await;
    let left = files(&server);
    for folder in ["/A", "/A/B", "/A/B/C"] {
        storage.create_folder(folder).await.unwrap();
        put(&storage, &format!("{folder}/a.txt"), &Expect::Absent, "text").await.unwrap();
    }
    server.control.fail(std::iter::repeat_n(Fault::None, passes).chain([Fault::Refused(503)]));
    let _ = storage.delete_folder("/A").await;
    server.control.fail_no_more();
    // After an error, a storage rests for a moment.
    tokio::time::sleep(std::time::Duration::from_millis(3_100)).await;
    // Everything that is still there can be opened.
    let mut folders = vec!["/".to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in storage.list(&folder).await.unwrap() {
            if entry.folder {
                folders.push(format!("{folder}{}/", entry.name));
            }
        }
    }
    let answer = storage.delete_folder("/A").await;
    assert!(matches!(answer, Ok(()) | Err(Error::Absent)), "{passes}: {answer:?}");
    storage.sweep().await;
    assert_eq!(storage.list("/").await.unwrap(), []);
    assert_eq!(files(&server), left, "{passes}");
}

#[tokio::test]
async fn what_comes_into_a_folder_while_it_is_deleted_brings_it_back() {
    for taken in [false, true] {
        let (server, storage) = vault().await;
        let other = open(&server, "", &PASSWORD);
        storage.create_folder("/Notes").await.unwrap();
        put(&storage, "/Notes/a.txt", &Expect::Absent, "old").await.unwrap();
        let file = new(&server, put(&storage, "/Notes/b.txt", &Expect::Absent, "new")).await.remove(0);
        let late = server.control.read(&file).unwrap();
        server.control.remove(&file);
        storage.list("/Notes").await.unwrap();
        // The folder is out of sight, and its content is still there.
        server.control.fail([Fault::None, Fault::Refused(503)]);
        assert!(matches!(storage.delete_folder("/Notes").await, Err(Error::Unreachable(_))));
        assert_eq!(names(&other, "/").await, Vec::<String>::new());
        server.control.write(&file, late);
        if taken {
            other.create_folder("/Notes").await.unwrap();
        }
        tokio::time::sleep(std::time::Duration::from_millis(3_100)).await;
        storage.sweep().await;
        let folder = if taken { "/Notes 2" } else { "/Notes" };
        assert_eq!(names(&other, folder).await, ["a.txt", "b.txt"]);
        assert_eq!(get(&other, &format!("{folder}/b.txt")).await.unwrap(), b"new");
        assert_eq!(names(&storage, "/").await, if taken { vec!["Notes", "Notes 2"] } else { vec!["Notes"] });
    }
}

#[tokio::test]
async fn a_part_costs_only_this_part() {
    let (server, storage) = vault().await;
    let content: Vec<u8> = (0..5_000_000_u32).map(|at| (at >> 3) as u8 ^ at as u8).collect();
    let file = new(&server, put(&storage, "/film.mov", &Expect::Absent, content.clone())).await.remove(0);
    let entry = storage.look("/film.mov", false).await.unwrap();
    for mark in [entry.mark, None] {
        let mut reader = storage.open("/film.mov", entry.size, mark.clone());
        for start in [4_999_990, 0, 32_767, 32_768, 1_234_567, 3_000_000] {
            let end = (start + 40_000).min(content.len());
            assert!(reader.read(start as u64..end as u64).await.unwrap() == content[start..end], "{start}");
            let mut part = storage.stream("/film.mov", start as u64..end as u64, mark.as_ref()).await.unwrap();
            let mut found = Vec::new();
            while let Some(piece) = futures_util::StreamExt::next(&mut part).await {
                found.extend_from_slice(&piece.unwrap());
            }
            assert!(found == content[start..end], "{start}");
        }
    }
    let longest = server.control.asked(&file).into_iter().map(|range| range.end - range.start).max().unwrap();
    assert!(longest < 1_200_000, "{longest}");
}

#[tokio::test]
async fn accents_are_written_like_in_cryptomator() {
    let (server, storage) = vault().await;
    let (short, long) = ("/Gr\u{fc}sse", "/Gru\u{308}sse");
    let entry = put(&storage, long, &Expect::Absent, "one").await.unwrap();
    assert_eq!(entry.name, short[1..]);
    assert_eq!(names(&storage, "/").await, [&short[1..]]);
    assert_eq!(put(&storage, short, &Expect::Absent, "two").await, Err(Error::Exists));
    assert_eq!(get(&open(&server, "", &PASSWORD), long).await.unwrap(), b"one");
    storage.rename(long, short, false).await.unwrap();
    storage.delete_file(long, entry.mark.as_ref()).await.unwrap();
    storage.create_folder(long).await.unwrap();
    put(&storage, &format!("{long}/{}", &long[1..]), &Expect::Absent, "two").await.unwrap();
    assert_eq!(get(&storage, &format!("{short}{short}")).await.unwrap(), b"two");
}

/// The server keeps the encrypted files, and every one of them has another key.
#[tokio::test]
async fn an_earlier_version_can_be_read() {
    let server = TestServer::empty().unwrap();
    for folder in ["", "/dav", "/dav/files", "/dav/files/bea"] {
        server.control.create_folder(&format!("/remote.php{folder}"));
    }
    let address = format!("{}/remote.php/dav/files/bea", server.address());
    let target = Target::new(Provider::WebDav, &[("address", &address), ("vault", "cryptomator")]);
    assert!(target.keeps_versions());
    let mut secrets = Secrets::default();
    secrets.0.insert("vault".to_owned(), PASSWORD.clone());
    let storage = Storage::new(&target, &secrets).unwrap();
    storage.create_vault().await.unwrap();
    storage.create_folder("/Plans").await.unwrap();

    let long = format!("/Plans/{}.txt", "long ".repeat(40));
    for path in ["/Plans/a.txt", &long] {
        let contents = [vec![b'1'; 5], vec![b'2'; 70_000], Vec::new(), vec![b'3'; 32_768]];
        let mut expect = Expect::Absent;
        for content in &contents {
            expect = Expect::Same(put(&storage, path, &expect, content.clone()).await.unwrap().mark.unwrap());
        }
        let found = storage.versions(path).await.unwrap();
        assert_eq!(found.iter().map(|version| version.size).collect::<Vec<_>>(), [0, 70_000, 5]);
        for (version, content) in found.iter().zip(contents[..3].iter().rev()) {
            let pieces: Vec<_> = storage.version(path, version).await.unwrap().try_collect().await.unwrap();
            assert!(pieces.concat() == *content, "{}", version.size);
        }
    }

    // The folder has another name now, but on the server the files in it are still in the same place.
    storage.rename("/Plans", "/Old plans", true).await.unwrap();
    assert_eq!(storage.versions("/Old plans/a.txt").await.unwrap().len(), 3);
    assert_eq!(storage.versions("/Plans/a.txt").await, Err(Error::Absent));

    // Apache keeps none, encrypted or not.
    let (_server, plain) = vault().await;
    put(&plain, "/a.txt", &Expect::Absent, "text").await.unwrap();
    assert!(matches!(plain.versions("/a.txt").await, Err(Error::Refused(_))));
}
