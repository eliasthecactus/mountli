//! What every storage has to be able to do. Runs against real servers, see `servers.sh`.
#![allow(clippy::unwrap_used)]

use std::{
    collections::BTreeMap,
    path::Path,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use futures_util::{StreamExt, stream};
use mountli_storage::{
    Entry, Error, Expect, Guard, Heard, Progress, Provider, Secrets, Source, Storage, Target, nextcloud::Visit,
};
use serde::Deserialize;

#[derive(Clone, Deserialize)]
struct Server {
    name: String,
    #[serde(flatten)]
    target: Target,
    secrets: Secrets,
    /// Whether it keeps earlier versions.
    #[serde(default)]
    versions: bool,
    /// A test server that compares first and deletes a moment later. The real one does both in one step.
    #[serde(default)]
    gap: bool,
}

/// Several tests use the same server at the same time, and some clocks give them the same time.
fn unique() -> String {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    format!("{time} {} {}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed))
}

const NAMES: [&str; 9] = [
    "plain.txt",
    "two  spaces and 100%.txt",
    "Grüsse aus Zürich.txt",
    "Gru\u{308}sse.txt",
    "question? & more + #1.txt",
    "it's [here] {now}; a=b, c@d!.txt",
    "日本語 🏔️.txt",
    ".hidden",
    "UPPER and lower.TXT",
];

/// The same bytes for the same number, and different ones everywhere in the file.
fn content(seed: u8, size: usize) -> Vec<u8> {
    (0..size).map(|at| (at as u32).wrapping_mul(2_654_435_761).to_le_bytes()[2] ^ seed).collect()
}

async fn put(storage: &Storage, path: &str, expect: Expect, bytes: Vec<u8>) -> Result<Entry, Error> {
    storage.replace(path, &expect, &Source::bytes(bytes), &Progress::default()).await
}

/// Accents can be written in two ways, and some servers decide for one of them.
fn alike(name: &str) -> String {
    name.replace("u\u{308}", "ü")
}

fn names(mut entries: Vec<Entry>) -> Vec<String> {
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries.into_iter().map(|entry| entry.name).collect()
}

/// Everything once more in an encrypted folder. Nothing may be different there.
async fn check_encrypted(server: Server) {
    let Server { name, mut target, mut secrets, versions, gap } = server;
    if target.provider == Provider::Sftp {
        let Err(Error::Fingerprint(found)) = Storage::new(&target, &secrets).unwrap().list("/").await else {
            panic!("the key was not compared")
        };
        target.options.insert("fingerprint".to_owned(), found);
    }
    let plain = Storage::new(&target, &secrets).unwrap();
    let folder = format!("/Vault {}", unique());
    plain.create_folder(&folder).await.unwrap();
    // Without a folder, SSH starts at the home of this person and not at the top.
    let inside = match target.get("folder") {
        "" if target.provider == Provider::Sftp => folder[1..].to_owned(),
        around => format!("{}{folder}", around.trim_end_matches('/')),
    };
    target.options.insert("folder".to_owned(), inside);
    secrets.0.insert("vault".to_owned(), "a public password".to_owned());
    let storage = Storage::new(&target, &secrets).unwrap();
    assert_eq!(storage.list("/").await, Err(Error::NoVault { empty: true }), "{name}");
    storage.create_vault().await.unwrap();
    secrets.0.insert("vault".to_owned(), "another public password".to_owned());
    assert_eq!(Storage::new(&target, &secrets).unwrap().list("/").await, Err(Error::Password), "{name}");
    secrets.0.insert("vault".to_owned(), "a public password".to_owned());
    check(Server { name: format!("{name}, encrypted"), target, secrets, versions, gap }).await;
    assert_eq!(names(plain.list(&folder).await.unwrap()), ["d", "masterkey.cryptomator", "vault.cryptomator"]);
    plain.delete_folder(&folder).await.unwrap();
}

async fn check(server: Server) {
    let Server { name, mut target, secrets, versions, gap } = server;
    let start = Instant::now();
    let mut storage = Storage::new(&target, &secrets).unwrap();
    if target.provider == Provider::Sftp && target.get("fingerprint").is_empty() {
        // Before anybody has said that this is the right server, not even the login is sent.
        let Err(Error::Fingerprint(found)) = storage.list("/").await else { panic!("the key was not compared") };
        assert!(found.starts_with("SHA256:"));
        target.options.insert("fingerprint".to_owned(), found);
        storage = Storage::new(&target, &secrets).unwrap();
    }
    if !target.get("user").is_empty() {
        let mut wrong = secrets.clone();
        wrong.0 = BTreeMap::from([("password".to_owned(), "d3Jvbmc=".to_owned())]);
        wrong.0.extend(secrets.0.get("vault").map(|password| ("vault".to_owned(), password.clone())));
        let answer = Storage::new(&target, &wrong).unwrap().list("/").await;
        assert_eq!(answer, Err(Error::Login), "{name}");
    }

    if name == "Nextcloud" {
        // The page and the place for the answer belong to this server, and nobody has confirmed anything yet.
        let visit = Visit::start(target.get("address")).await.unwrap();
        assert!(visit.address().contains("/login/v2/flow/"));
        assert!(visit.ask().await.unwrap().is_none());
    }

    let top = format!("/Test {}", unique());
    storage.create_folder(&top).await.unwrap();
    storage.create_folder(&top).await.unwrap();
    assert!(names(storage.list("/").await.unwrap()).contains(&top[1..].to_owned()));
    assert_eq!(storage.list(&top).await.unwrap(), []);
    assert_eq!(storage.list(&format!("{top}/nothing")).await, Err(Error::Absent));
    assert_eq!(storage.look(&format!("{top}/nothing"), false).await, Err(Error::Absent));
    assert_eq!(storage.look(&format!("{top}/nothing"), true).await, Err(Error::Absent));
    assert!(storage.look(&top, true).await.unwrap().folder);
    assert_eq!(storage.look(&top, false).await, Err(Error::Absent));

    // Names and sizes.
    let folder = format!("{top}/Names & more 100%");
    storage.create_folder(&folder).await.unwrap();
    for (number, name) in NAMES.iter().enumerate() {
        let size = [0, 1, 70_000][number % 3];
        let path = format!("{folder}/{name}");
        let entry = put(&storage, &path, Expect::Absent, content(number as u8, size)).await;
        let entry = entry.unwrap_or_else(|error| panic!("{name:?}: {error:?}"));
        assert_eq!((alike(&entry.name), entry.size, entry.folder), (alike(name), size as u64, false));
        let mut reader = storage.open(&path, entry.size, entry.mark);
        assert_eq!(reader.read(0..size as u64).await.unwrap(), content(number as u8, size), "{name}");
    }
    let listed = storage.list(&folder).await.unwrap();
    let (mut found, mut wanted) = (names(listed.clone()), NAMES.to_vec());
    found.sort_by_key(|name| alike(name));
    wanted.sort_by_key(|name| alike(name));
    assert_eq!(
        found.iter().map(|name| alike(name)).collect::<Vec<_>>(),
        wanted.iter().map(|name| alike(name)).collect::<Vec<_>>()
    );
    for entry in &listed {
        let looked = storage.look(&format!("{folder}/{}", entry.name), false).await.unwrap();
        assert_eq!(looked.size, entry.size);
        assert!(looked.mark.as_ref().unwrap().same(entry.mark.as_ref().unwrap()), "{looked:?} {entry:?}");
        let age = entry.modified.unwrap().elapsed().unwrap_or_default();
        assert!(age < Duration::from_secs(600), "{entry:?}");
    }

    // A file that is sent in parts, and parts of it.
    let big = content(9, 21_000_003);
    let path = format!("{top}/Big file.bin");
    let progress = Progress::default();
    let mut source = Source::bytes(big.clone());
    source.modified = Some(UNIX_EPOCH + Duration::from_secs(1_234_567_890));
    let entry = storage.replace(&path, &Expect::Absent, &source, &progress).await.unwrap();
    assert!(progress.bytes() >= source.size(), "{}", progress.bytes());
    let keeps = entry.modified == source.modified;
    let mut reader = storage.open(&path, entry.size, entry.mark.clone());
    for start in [0, 12_345_678, 20_999_990, 5, 1_000_000] {
        let end = (start + 100_000).min(big.len());
        assert_eq!(reader.read(start as u64..end as u64).await.unwrap(), big[start..end], "{start}");
    }
    let mut whole = storage.stream(&path, 0..entry.size, entry.mark.as_ref()).await.unwrap();
    let mut found = Vec::new();
    while let Some(piece) = whole.next().await {
        found.extend_from_slice(&piece.unwrap());
    }
    assert!(found == big);

    // Only the right version is replaced or deleted.
    let old = entry.mark.unwrap();
    let new = put(&storage, &path, Expect::Same(old.clone()), content(1, 20)).await.unwrap();
    let again = put(&storage, &path, Expect::Same(old.clone()), content(2, 30)).await;
    assert_eq!(again, Err(Error::Changed));
    assert_eq!(put(&storage, &path, Expect::Absent, content(2, 30)).await, Err(Error::Exists));
    assert_eq!(storage.delete_file(&path, Some(&old)).await, Err(Error::Changed));
    assert_eq!(storage.open(&path, 20, new.mark.clone()).read(0..20).await.unwrap(), content(1, 20));
    let old_reader = storage.open(&path, 21_000_003, Some(old)).read(0..20).await;
    // A storage that keeps every version can still read the old one. It must never pass the new one off as the old.
    let fits = old_reader.as_ref().is_ok_and(|found| *found == big[..20]);
    assert!(old_reader.is_err() || fits || storage.guard() == Guard::Look, "{old_reader:?}");
    // A network share cannot delete a folder while somebody reads a file in it.
    drop((reader, whole));

    // Earlier versions. A Nextcloud names them after their second, and thins out those that are close together.
    let history = format!("{top}/History & 100%.txt");
    let first = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let mut mark = None;
    for number in 0..3 {
        let mut source = Source::bytes(content(number, 10 + usize::from(number)));
        source.modified = Some(first + Duration::from_secs(3_600 * u64::from(number)));
        let expect = mark.take().map_or(Expect::Absent, Expect::Same);
        mark = storage.replace(&history, &expect, &source, &Progress::default()).await.unwrap().mark;
    }
    let found = storage.versions(&history).await;
    if !target.keeps_versions() {
        assert!(matches!(found, Err(Error::Refused(_))), "{name}: {found:?}");
    } else if versions {
        let found = found.unwrap();
        assert_eq!(found.iter().map(|version| version.size).collect::<Vec<_>>(), [11, 10], "{name}: {found:?}");
        for (version, number) in found.iter().zip([1, 0]) {
            let mut pieces = storage.version(&history, version).await.unwrap();
            let mut bytes = Vec::new();
            while let Some(piece) = pieces.next().await {
                bytes.extend_from_slice(&piece.unwrap());
            }
            assert_eq!(bytes, content(number, 10 + usize::from(number)), "{name}");
        }
    } else {
        assert_eq!(found, Ok(Vec::new()), "{name}");
    }
    storage.delete_file(&history, None).await.unwrap();

    locks_keep_others_out(
        &storage,
        &Storage::new(&target, &secrets).unwrap(),
        &format!("{top}/Lock & key.docx"),
        &name,
    )
    .await;

    others_are_heard(&storage, &Storage::new(&target, &secrets).unwrap(), &top, &name).await;

    // New names.
    let other = format!("{top}/Small ä file.bin");
    storage.rename(&path, &other, false).await.unwrap();
    assert_eq!(storage.look(&path, false).await, Err(Error::Absent));
    assert_eq!(storage.look(&other, false).await.unwrap().size, 20);
    put(&storage, &path, Expect::Absent, content(3, 3)).await.unwrap();
    assert_eq!(storage.rename(&path, &other, false).await, Err(Error::Exists));
    let moved = format!("{top}/Moved");
    storage.create_folder(&format!("{folder}/Inside")).await.unwrap();
    put(&storage, &format!("{folder}/Inside/deep.txt"), Expect::Absent, content(4, 4)).await.unwrap();
    storage.rename(&folder, &moved, true).await.unwrap();
    assert_eq!(storage.list(&folder).await, Err(Error::Absent));
    assert_eq!(storage.list(&moved).await.unwrap().len(), NAMES.len() + 1);
    assert_eq!(names(storage.list(&format!("{moved}/Inside")).await.unwrap()), ["deep.txt"]);
    assert_eq!(names(storage.list(&top).await.unwrap()), ["Big file.bin", "Moved", "Small ä file.bin"]);

    // A folder stays when its last file goes.
    storage.delete_file(&format!("{moved}/Inside/deep.txt"), None).await.unwrap();
    assert_eq!(storage.list(&format!("{moved}/Inside")).await.unwrap(), []);
    let mark = storage.look(&other, false).await.unwrap().mark;
    storage.delete_file(&other, mark.as_ref()).await.unwrap();
    assert_eq!(storage.look(&other, false).await, Err(Error::Absent));

    a_link_goes_without_its_target(&storage, &name).await;
    a_link_to_another_disk_goes_alone(&storage, &name).await;
    names_of_another_system_can_go(&storage, &name).await;
    if name == "Nextcloud" {
        the_trash_gives_everything_back(&storage, &format!("{top}/Trash & more")).await;
    } else {
        assert!(target.has_trash() || storage.trash().await == Err(Error::NoTrash), "{name}");
    }

    // More files than fit into one answer.
    let many = format!("{top}/Many");
    storage.create_folder(&many).await.unwrap();
    // The layer that encrypts asks several times for each of them, which takes ten minutes with Nextcloud.
    let count = if secrets.get("vault").is_empty() { 1_050 } else { 150 };
    let files = stream::iter(0..count).map(|number| {
        let (storage, path) = (&storage, format!("{many}/{number}.txt"));
        async move { put(storage, &path, Expect::Absent, vec![b'x'; number % 7]).await.unwrap() }
    });
    files.buffer_unordered(8).collect::<Vec<_>>().await;
    assert_eq!(storage.list(&many).await.unwrap().len(), count);

    // Only this folder goes, and nothing beside it or above it.
    let beside = format!("{top} beside.txt");
    put(&storage, &beside, Expect::Absent, content(5, 5)).await.unwrap();
    storage.delete_folder(&many).await.unwrap();
    assert_eq!(names(storage.list(&top).await.unwrap()), ["Big file.bin", "Moved"]);

    folders_move_completely(&storage, &format!("{top}/Moves"), gap).await;

    storage.delete_folder(&top).await.unwrap();
    assert_eq!(storage.list(&top).await, Err(Error::Absent));
    storage.delete_file(&beside, None).await.unwrap();
    let guard = if storage.guard() == Guard::Server { "the server itself" } else { "a look right before" };
    let time = if keeps { "kept" } else { "not kept" };
    let space = storage.space().await.unwrap().is_some();
    assert!(space || !name.contains("Nextcloud"), "the account there has a limit");
    println!("{name}: fine after {:.1?}. Guard: {guard}. Times: {time}. Space: {space}", start.elapsed());
}

/// Something changes, and a server that can tell says it.
async fn others_are_heard(storage: &Storage, other: &Storage, top: &str, name: &str) {
    let Some(mut watch) = storage.watch().await.unwrap() else {
        assert!(!name.contains("Nextcloud") && !name.contains("Samba"), "{name}");
        return;
    };
    let path = format!("{top}/Heard ä.txt");
    let mark = put(other, &path, Expect::Absent, content(1, 5)).await.unwrap().mark;
    let heard = async {
        loop {
            match watch.next(Duration::from_millis(200)).await.unwrap() {
                // Other tests are busy on the same server.
                Heard::Folders(folders) if !folders.contains(top) => {}
                heard => return heard,
            }
        }
    };
    match tokio::time::timeout(Duration::from_secs(20), heard).await {
        Ok(heard) if !name.contains("encrypted") && name.contains("Samba") => {
            assert!(matches!(heard, Heard::Folders(_)), "{name}");
        }
        Ok(_) => {}
        // Samba 4.19 listens at the link, where nothing happens. Mountli also asks by itself on every network share.
        Err(_) => {
            assert!(name.contains("behind a link") && !watch.complete(), "{name}");
            println!("{name}: says nothing");
        }
    }
    other.delete_file(&path, mark.as_ref()).await.unwrap();
}

/// A document that is open on one device, and another one that wants it.
async fn locks_keep_others_out(storage: &Storage, other: &Storage, path: &str, name: &str) {
    let (folder, file) = path.rsplit_once('/').unwrap();
    let mut mark = put(storage, path, Expect::Absent, content(6, 10)).await.unwrap().mark.unwrap();
    let locked = storage.lock(path).await.unwrap().is_some();
    // A Nextcloud brings its locks along since version 34.
    assert_eq!(locked, ["WebDAV of Apache", "Nextcloud"].contains(&name), "{name}");
    if locked {
        let who = Error::Locked("anna".to_owned());
        assert_eq!(other.taken(folder).await.unwrap().get(file).map(String::as_str), Some("anna"), "{name}");
        assert!(storage.taken(folder).await.unwrap().is_empty());
        assert_eq!(other.lock(path).await, Err(who.clone()));
        assert_eq!(put(other, path, Expect::Same(mark.clone()), content(7, 11)).await, Err(who.clone()));
        assert_eq!(other.rename(path, &format!("{folder}/New.docx"), false).await, Err(who.clone()));
        assert_eq!(other.delete_file(path, None).await, Err(who));
        // Every save keeps it locked, also if the server drops a lock together with the old file.
        for number in 0..2 {
            mark = put(storage, path, Expect::Same(mark), content(8 + number, 12)).await.unwrap().mark.unwrap();
            assert_eq!(other.taken(folder).await.unwrap().len(), 1, "{name}");
        }
        // Without a lock that is still there, a save goes on as usual.
        let token = storage.lock_of(path).unwrap();
        other.remember_lock(path, &token);
        other.unlock(path).await.unwrap();
        mark = put(storage, path, Expect::Same(mark), content(9, 13)).await.unwrap().mark.unwrap();
        storage.lock(path).await.unwrap();
    }
    storage.delete_file(path, Some(&mark)).await.unwrap();
    assert!(storage.taken(folder).await.unwrap().is_empty(), "{name}");
}

/// The numbers of two disks are the same, so they say nothing about a link from one to the other.
async fn a_link_to_another_disk_goes_alone(storage: &Storage, name: &str) {
    let there = [format!("{name}/File.txt"), format!("{name}/Deep/File.txt"), format!("{name}.txt")];
    if storage.look(&format!("/Disk two/{}", there[0]), false).await.is_err() {
        assert!(
            !name.starts_with("Samba of Alpine") || name.contains("behind") || name.contains("encrypted"),
            "{name}"
        );
        return;
    }
    for (link, folder) in [(name.to_owned(), true), (format!("{name}.txt"), false)] {
        let (path, aside) = (format!("/Disk one/{link}"), format!("/Disk one/Moved {link}"));
        let moved = storage.rename(&path, &aside, folder).await;
        let at = if moved.is_ok() { &aside } else { &path };
        let gone = if folder { storage.delete_folder(at).await } else { storage.delete_file(at, None).await };
        println!("{name}: to another disk, folder {folder}: {moved:?}, {gone:?}");
        for file in &there {
            let size = storage.look(&format!("/Disk two/{file}"), false).await.map(|entry| entry.size);
            assert_eq!(size, Ok(6), "{name}: {file}");
        }
    }
}

/// Only a real server shows that the names, the places and the numbers are what Mountli takes them for.
/// Somebody else can put a link into a shared folder. Whoever deletes it must not delete what it leads to. Every folder
/// in here has one link and a file of its own, made by `servers/links.sh`. Some servers show links as files or not at
/// all, and some do not know themselves that it is one. Then Mountli has to say no before anything is gone.
async fn a_link_goes_without_its_target(storage: &Storage, name: &str) {
    let top = format!("/Links of {name}");
    let found = match storage.list(&top).await {
        Err(Error::Absent) => return,
        found => found.unwrap(),
    };
    let size = async |path: &str| storage.look(path, false).await.map(|entry| entry.size);
    let others = async |after: &str| {
        for path in
            [format!("{top}/Other/File.txt"), format!("{top}/Other/Deep/File.txt"), format!("/Stays of {name}.txt")]
        {
            assert_eq!(size(&path).await, Ok(6), "{name}: {path} after {after}");
        }
        assert!(storage.look(&format!("{top}/Empty"), true).await.is_ok(), "{name}: the empty folder after {after}");
    };
    others("nothing").await;
    let mut wrong = Vec::new();
    for entry in found.iter().filter(|entry| !["Other", "Empty"].contains(&entry.name.as_str())) {
        let (path, link) = (format!("{top}/{}", entry.name), entry.name.starts_with("Link"));
        let inside = if entry.folder { names(storage.list(&path).await.unwrap()) } else { Vec::new() };
        if link && entry.folder {
            // Whoever opens a link works in the folder that it leads to.
            let (new, later, folder) = (format!("{path}/New.txt"), format!("{path}/Later.txt"), format!("{path}/New"));
            put(storage, &new, Expect::Absent, content(1, 9)).await.unwrap();
            storage.rename(&new, &later, false).await.unwrap_or_else(|error| panic!("{name}: {new}: {error:?}"));
            storage.delete_file(&later, None).await.unwrap_or_else(|error| panic!("{name}: {later}: {error:?}"));
            storage.create_folder(&folder).await.unwrap();
            storage.delete_folder(&folder).await.unwrap_or_else(|error| panic!("{name}: {folder}: {error:?}"));
        }
        let aside = format!("{top}/Moved {}", entry.name);
        let moved = storage.rename(&path, &aside, entry.folder).await;
        others(&format!("moving {}", entry.name)).await;
        if moved.is_ok() {
            storage.rename(&aside, &path, entry.folder).await.unwrap();
        } else if !link || name.contains("SSH") || !matches!(moved, Err(Error::Refused(_))) {
            wrong.push(format!("moving {}: {moved:?}", entry.name));
        }
        let answer = match entry.folder {
            true => storage.delete_folder(&path).await,
            false => storage.delete_file(&path, None).await,
        };
        println!("{name}: {} {inside:?}: {moved:?}, {answer:?}", entry.name);
        let fine = match &answer {
            Ok(()) => storage.look(&path, entry.folder).await == Err(Error::Absent),
            // Nobody hears of a link that the server does not show, until the folder is not empty at the end.
            Err(Error::Refused(_)) if name.contains("ProFTPD") || entry.name == "To nowhere" => true,
            Err(Error::Refused(_)) => link || size(&format!("{path}/Own.txt")).await == Ok(6),
            Err(_) => false,
        };
        if !fine || (answer.is_err() && name.contains("SSH")) {
            wrong.push(format!("{}: {answer:?}", entry.name));
        }
        others(&entry.name).await;
    }
    assert!(wrong.is_empty(), "{name}: {wrong:#?}");
}

/// Samba shows names that Windows does not allow in another way. Mountli must not take that for a link.
async fn names_of_another_system_can_go(storage: &Storage, name: &str) {
    let top = format!("/Names of {name}");
    let found = match storage.list(&top).await {
        Err(Error::Absent) => return,
        found => found.unwrap(),
    };
    println!("{name}: {:?}", names(found.clone()));
    for entry in found {
        let path = format!("{top}/{}", entry.name);
        if entry.folder {
            let away = format!("{top}/{}", storage.away(&entry.name));
            storage.rename(&path, &away, true).await.unwrap_or_else(|error| panic!("{name}: moving {path}: {error:?}"));
            storage.delete_folder(&away).await.unwrap_or_else(|error| panic!("{name}: {path}: {error:?}"));
            assert_eq!(storage.look(&away, true).await, Err(Error::Absent), "{name}: {path}");
        } else {
            storage.delete_file(&path, None).await.unwrap_or_else(|error| panic!("{name}: {path}: {error:?}"));
        }
    }
    assert_eq!(storage.list(&top).await.unwrap(), [], "{name}");
}

async fn the_trash_gives_everything_back(storage: &Storage, top: &str) {
    let (folder, file) = (format!("{top}/Grüsse 100% <1>"), format!("{top}/Plan & {{2}}.txt"));
    let inside = format!("{folder}/日本語 #1.txt");
    storage.create_folder(top).await.unwrap();
    storage.create_folder(&folder).await.unwrap();
    put(storage, &file, Expect::Absent, content(1, 11)).await.unwrap();
    put(storage, &inside, Expect::Absent, content(2, 12)).await.unwrap();
    // Somebody else has a file with the same name somewhere else.
    storage.create_folder(&format!("{top}/Other")).await.unwrap();
    put(storage, &format!("{top}/Other/Plan & {{2}}.txt"), Expect::Absent, content(3, 13)).await.unwrap();

    storage.delete_file(&inside, None).await.unwrap();
    let away = format!("{top}/{}", storage.away("Grüsse 100% <1>"));
    storage.rename(&folder, &away, true).await.unwrap();
    storage.delete_folder(&away).await.unwrap();
    storage.delete_file(&file, None).await.unwrap();
    let here = async || {
        let trash = storage.trash().await.unwrap();
        trash.items.into_iter().filter(|item| item.place.starts_with(top)).collect::<Vec<_>>()
    };
    let found = here().await;
    let mut about: Vec<_> = found.iter().map(|item| (&*item.name, &*item.place, item.folder, item.size)).collect();
    about.sort();
    // Before its name changed, this folder had the file that was deleted first.
    let wanted = [
        ("Grüsse 100% <1>", top, true, Some(0)),
        ("Plan & {2}.txt", top, false, Some(11)),
        ("日本語 #1.txt", folder.as_str(), false, Some(12)),
    ];
    assert_eq!(about, wanted);
    assert!(found.iter().all(|item| item.deleted.unwrap().elapsed().unwrap_or_default() < Duration::from_secs(600)));
    let id = |name: &str| found.iter().find(|item| item.name == name).unwrap().id.clone();

    // Without its folder it would end up at the top of the account.
    assert_eq!(storage.recover(&id("日本語 #1.txt")).await, Err(Error::NoFolder));
    assert_eq!(here().await, found);
    assert_eq!(storage.recover(&id("Grüsse 100% <1>")).await, Ok(folder.clone()));
    assert_eq!(storage.recover(&id("日本語 #1.txt")).await, Ok(inside.clone()));
    put(storage, &file, Expect::Absent, content(4, 14)).await.unwrap();
    let beside = format!("{top}/Plan & {{2}} (restored).txt");
    assert_eq!(storage.recover(&id("Plan & {2}.txt")).await, Ok(beside.clone()));
    for (path, number, size) in [(&inside, 2, 12), (&file, 4, 14), (&beside, 1, 11)] {
        assert_eq!(
            storage.open(path, size, None).read(0..size).await.unwrap(),
            content(number, size as usize),
            "{path}"
        );
    }
    assert_eq!(here().await, []);
    assert_eq!(storage.recover(&id("Plan & {2}.txt")).await, Err(Error::Absent));
    storage.delete_folder(top).await.unwrap();
}

/// Some storages have no real folders. Then every file moves by itself, which takes a while and can stop halfway.
async fn folders_move_completely(storage: &Storage, top: &str, gap: bool) {
    let (from, to) = (format!("{top}/From"), format!("{top}/To"));
    storage.create_folder(top).await.unwrap();
    storage.create_folder(&from).await.unwrap();
    for number in 0..40 {
        put(storage, &format!("{from}/{number}.txt"), Expect::Absent, content(number, 9)).await.unwrap();
    }

    // Somebody else goes on working in there.
    let others = async {
        let mut saved = Vec::new();
        // A server with real folders may refuse the move while somebody writes.
        for number in 0..if storage.moves_folders() { 0 } else { 12 } {
            let (name, expect) = match storage.look(&format!("{from}/{number}.txt"), false).await {
                Ok(entry) if number % 2 == 0 && !gap => (format!("{number}.txt"), Expect::Same(entry.mark.unwrap())),
                _ => (format!("new {number}.txt"), Expect::Absent),
            };
            if put(storage, &format!("{from}/{name}"), expect, content(number, 11)).await.is_ok() {
                saved.push(name);
            }
        }
        saved
    };
    let (moved, saved) = tokio::join!(storage.rename(&from, &to, true), others);
    assert_eq!(moved, Ok(()));
    for name in saved {
        let mut sizes = Vec::new();
        for folder in [&to, &from] {
            sizes.extend(storage.look(&format!("{folder}/{name}"), false).await.map(|entry| entry.size));
        }
        assert!(sizes.contains(&11), "{name}, which was saved during the move, is gone: {sizes:?}");
    }
    assert!(storage.list(&to).await.unwrap().len() >= 40);

    // A folder that is there already stays what it is.
    let other = format!("{top}/Other");
    storage.create_folder(&other).await.unwrap();
    assert_eq!(storage.rename(&other, &to, true).await, Err(Error::Exists));
    assert_eq!(storage.list(&other).await.unwrap(), []);
    if storage.moves_folders() {
        return;
    }

    // Other programs create only files there. It is a folder all the same.
    let half = format!("{top}/Half");
    put(storage, &format!("{half}/a.txt"), Expect::Absent, content(1, 7)).await.unwrap();
    assert_eq!(storage.look(&half, true).await.map(|entry| (entry.name, entry.folder)), Ok(("Half".to_owned(), true)));
    assert_eq!(storage.rename(&other, &half, true).await, Err(Error::Exists));

    // The connection broke when two of four files were copied, and then somebody saved one of them again.
    let mut files = BTreeMap::new();
    for (name, size) in [("a.txt", 7), ("b.txt", 7), ("Deep/c.txt", 7), ("d.txt", 7)] {
        let entry = put(storage, &format!("{other}/{name}"), Expect::Absent, content(1, size)).await.unwrap();
        files.insert(name, (entry.mark, entry.size));
    }
    put(storage, &format!("{half}/d.txt"), Expect::Absent, content(1, 7)).await.unwrap();
    let old = files["d.txt"].0.clone().unwrap();
    put(storage, &format!("{other}/d.txt"), Expect::Same(old), content(2, 8)).await.unwrap();
    let sign = serde_json::json!({ "from": other, "files": files }).to_string();
    put(storage, &format!("{half}/.mountli-moving"), Expect::Absent, sign.into()).await.unwrap();
    assert_eq!(storage.rename(&other, &half, true).await, Ok(()));
    assert_eq!(names(storage.list(&half).await.unwrap()), ["Deep", "a.txt", "b.txt", "d.txt"]);
    assert_eq!(names(storage.list(&format!("{half}/Deep")).await.unwrap()), ["c.txt"]);
    assert_eq!(storage.look(&format!("{half}/d.txt"), false).await.unwrap().size, 8);
    assert_eq!(storage.look(&format!("{half}/.mountli-moving"), false).await, Err(Error::Absent));
    assert_eq!(storage.rename(&other, &half, true).await, Err(Error::Absent));
}

fn servers() -> impl Iterator<Item = Server> {
    let list = std::env::var("MOUNTLI_TEST_SERVERS").expect("MOUNTLI_TEST_SERVERS, see servers.sh");
    let servers: Vec<Server> = serde_json::from_slice(&std::fs::read(Path::new(&list)).unwrap()).unwrap();
    let only = std::env::var("ONLY").unwrap_or_default();
    servers.into_iter().filter(move |server| server.name.contains(&only))
}

/// A network share keeps small things beside the content, such as the coloured tags of Finder, and the day on which a
/// file was made. Somebody who saves it again must not lose them.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs servers, see servers.sh"]
async fn a_saved_file_keeps_its_tags() {
    for Server { target, secrets, .. } in servers().filter(|server| server.target.provider == Provider::Smb) {
        let storage = Storage::new(&target, &secrets).unwrap();
        let path = format!("/Tags {}.txt", unique());
        let name = format!("{}{path}", target.get("folder")).trim_start_matches('/').to_owned();
        let entry = put(&storage, &path, Expect::Absent, content(1, 10)).await.unwrap();

        let host = target.get("host");
        let config = smb2::ClientConfig {
            addr: if host.contains(':') { host.to_owned() } else { format!("{host}:445") },
            username: target.get("user").to_owned(),
            password: secrets.get("password").to_owned(),
            ..Default::default()
        };
        let mut other = smb2::SmbClient::connect(config).await.unwrap();
        let mut share = other.connect_share(target.get("share")).await.unwrap();
        other.write_stream(&share, &name, "tags", b"red").await.unwrap();
        let made = UNIX_EPOCH + Duration::from_secs(1_234_567_890);
        other.set_times(&share, &name, smb2::FileTimes::new().set_created(made)).await.unwrap();

        let mark = storage.look(&path, false).await.unwrap().mark.or(entry.mark).unwrap();
        put(&storage, &path, Expect::Same(mark), content(2, 20)).await.unwrap();
        assert_eq!(other.read_file(&mut share, &name).await.unwrap(), content(2, 20));
        assert_eq!(other.read_stream(&mut share, &name, "tags").await.unwrap(), b"red");
        assert_eq!(other.stat(&mut share, &name).await.unwrap().created.to_system_time(), Some(made));
        storage.delete_file(&path, None).await.unwrap();
    }
}

/// Somebody who does not know the name of the shared folder learns which ones there are.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs servers, see servers.sh"]
async fn a_server_names_its_shared_folders() {
    for Server { mut target, secrets, .. } in servers().filter(|server| server.target.provider == Provider::Smb) {
        for wrong in ["", "nothing"] {
            target.options.insert("share".to_owned(), wrong.to_owned());
            let answer = Storage::new(&target, &secrets).unwrap().list("/").await;
            assert!(matches!(&answer, Err(Error::Address(text)) if text.contains("files")), "{answer:?}");
        }
    }
}

/// Windows and Samba keep the name of an open file taken, even for the program that has it open.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs servers, see servers.sh"]
async fn nobody_waits_for_somebody_who_is_reading() {
    for Server { target, secrets, .. } in servers().filter(|server| server.target.provider == Provider::Smb) {
        let storage = Storage::new(&target, &secrets).unwrap();
        let unique = unique();
        let path = format!("/Film {unique}.mp4");
        let film = content(1, 9_000_000);
        let entry = put(&storage, &path, Expect::Absent, film.clone()).await.unwrap();
        let mut watching = storage.stream(&path, 0..entry.size, entry.mark.as_ref()).await.unwrap();
        let mut seen = watching.next().await.unwrap().unwrap().to_vec();

        put(&storage, &path, Expect::Same(entry.mark.unwrap()), content(2, 20)).await.unwrap();
        let also = storage.stream(&path, 0..20, None).await.unwrap();
        storage.delete_file(&path, None).await.unwrap();
        assert_eq!(storage.look(&path, false).await, Err(Error::Absent));
        put(&storage, &path, Expect::Absent, content(3, 30)).await.unwrap();
        while let Some(piece) = watching.next().await {
            seen.extend_from_slice(&piece.unwrap());
        }
        assert!(seen == film);
        drop((watching, also));
        storage.delete_file(&path, None).await.unwrap();
        let left = names(storage.list("/").await.unwrap());
        assert!(!left.iter().any(|name| name.contains(&unique)), "{left:?}");
    }
}

/// It needs no server. Windows does not allow all of the names.
#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn a_folder_of_this_computer_behaves_the_same() {
    let dir = tempfile::tempdir().unwrap();
    let target = Target::new(Provider::Local, &[("folder", dir.path().to_str().unwrap())]);
    let name = "A folder of this computer".to_owned();
    let server = Server { name, target, secrets: Secrets::default(), versions: false, gap: false };
    check(server.clone()).await;
    check_encrypted(server).await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs servers, see servers.sh"]
async fn every_server_behaves_the_same() {
    let both = |server: Server| async {
        check(server.clone()).await;
        check_encrypted(server).await;
    };
    let running: Vec<_> = servers().map(|server| (server.name.clone(), tokio::spawn(both(server)))).collect();
    let mut failed = Vec::new();
    for (name, test) in running {
        if test.await.is_err() {
            failed.push(name);
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}
