//! Everything that changes a file on a server, and everything that can go wrong with it.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mountli_storage::{AWAY, Error, Expect, Guard, Progress, Provider, Result, Secrets, Source, Storage, Target};
use mountli_testserver::{Fault, TestServer};

/// Servers behave in two ways, and the address tells which: some take conditions, others need a file next to the old one.
/// Nothing may be different in an encrypted folder, in both formats.
const KINDS: [(&str, &str); 6] = [
    ("", PLAIN),
    ("/remote.php/dav", PLAIN),
    ("", "cryptomator"),
    ("/remote.php/dav", "cryptomator"),
    ("", "rclone"),
    ("/remote.php/dav", "rclone"),
];
const PLAIN: &str = "";
const FORMATS: [&str; 3] = [PLAIN, "cryptomator", "rclone"];

struct Place {
    server: TestServer,
    storage: Storage,
    /// Another device, which knows nothing of the first one.
    other: Storage,
}

async fn place((start, format): (&str, &str)) -> Place {
    let server = TestServer::empty().unwrap();
    for (end, _) in start.match_indices('/').skip(1).chain([(start.len(), "")]).filter(|(end, _)| *end > 0) {
        server.control.create_folder(&start[..end]);
    }
    let address = format!("{}{start}", server.address().trim_end_matches('/'));
    let mut secrets = Secrets::default();
    if format != PLAIN {
        secrets.0.insert("vault".to_owned(), "a public password".to_owned());
    }
    let open =
        || Storage::new(&Target::new(Provider::WebDav, &[("address", &address), ("vault", format)]), &secrets).unwrap();
    let (storage, other) = (open(), open());
    if format != PLAIN {
        storage.create_vault().await.unwrap();
    }
    Place { server, storage, other }
}

async fn write(storage: &Storage, path: &str, expect: &Expect, text: &str) -> Result<mountli_storage::Entry> {
    storage.replace(path, expect, &Source::bytes(text.to_owned()), &Progress::default()).await
}

impl Place {
    async fn on_server(&self, path: &str) -> String {
        let size = self.other.look(path, false).await.unwrap().size;
        let content = self.other.open(path, size, None).read(0..size).await.unwrap();
        String::from_utf8(content.to_vec()).unwrap()
    }

    async fn write(&self, path: &str, expect: &Expect, text: &str) -> Result<mountli_storage::Entry> {
        write(&self.storage, path, expect, text).await
    }

    async fn somebody_else_writes(&self, path: &str, text: &str) {
        let mark = self.other.look(path, false).await.unwrap().mark.unwrap();
        write(&self.other, path, &Expect::Same(mark), text).await.unwrap();
    }

    /// Nothing unfinished may stay behind.
    async fn names(&self) -> Vec<String> {
        let unfinished = |path: &String| path.contains("/.mountli-") && !path.contains(AWAY);
        assert!(!self.server.control.all().keys().any(unfinished));
        let (mut names, mut folders) = (Vec::new(), vec![String::new()]);
        while let Some(folder) = folders.pop() {
            for entry in self.other.list(&format!("{folder}/")).await.unwrap() {
                let path = format!("{folder}/{}", entry.name);
                if entry.folder {
                    folders.push(path.clone());
                }
                names.push(path);
            }
        }
        names.sort();
        names
    }
}

#[tokio::test]
async fn a_file_is_new_then_replaced_then_gone() {
    for start in KINDS {
        let place = place(start).await;
        place.storage.create_folder("/Notes & more").await.unwrap();
        let path = "/Notes & more/Grüsse 100%.txt";
        let first = place.write(path, &Expect::Absent, "one").await.unwrap();
        assert_eq!((first.name.as_str(), first.size), ("Grüsse 100%.txt", 3));
        let second = place.write(path, &Expect::Same(first.mark.clone().unwrap()), "second").await.unwrap();
        assert_eq!(place.on_server(path).await, "second");
        assert_ne!(first.mark, second.mark);
        let listed = place.storage.list("/Notes & more").await.unwrap();
        assert_eq!(listed[0].mark, second.mark);
        assert_eq!(place.names().await, ["/Notes & more", path]);

        // An old mark neither replaces nor deletes.
        let old = first.mark.unwrap();
        assert_eq!(place.write(path, &Expect::Same(old.clone()), "third").await, Err(Error::Changed));
        assert_eq!(place.storage.delete_file(path, Some(&old)).await, Err(Error::Changed));
        assert_eq!(place.write(path, &Expect::Absent, "third").await, Err(Error::Exists));
        assert_eq!(place.on_server(path).await, "second");
        place.storage.delete_file(path, second.mark.as_ref()).await.unwrap();
        assert_eq!(place.write(path, &Expect::Same(old), "third").await, Err(Error::Absent));
        assert_eq!(place.names().await, ["/Notes & more"]);
        place.storage.delete_folder("/Notes & more").await.unwrap();
        assert_eq!(place.names().await, Vec::<String>::new());
    }
}

#[tokio::test]
async fn a_name_is_never_taken_from_somebody_else() {
    for start in KINDS {
        let place = place(start).await;
        place.write("/A.txt", &Expect::Absent, "a").await.unwrap();
        place.write("/B.txt", &Expect::Absent, "b").await.unwrap();
        assert_eq!(place.storage.rename("/A.txt", "/B.txt", false).await, Err(Error::Exists));
        place.storage.create_folder("/Old").await.unwrap();
        place.write("/Old/C.txt", &Expect::Absent, "c").await.unwrap();
        place.storage.rename("/Old", "/New", true).await.unwrap();
        place.storage.rename("/A.txt", "/New/A.txt", false).await.unwrap();
        assert_eq!(place.names().await, ["/B.txt", "/New", "/New/A.txt", "/New/C.txt"]);
    }
}

#[tokio::test]
async fn half_a_file_never_replaces_the_old_one() {
    for format in FORMATS {
        let place = place(("", format)).await;
        let old = place.write("/Letter.txt", &Expect::Absent, "the old letter").await.unwrap();
        place.server.control.fail([Fault::HalfAFile]);
        let result = place.write("/Letter.txt", &Expect::Same(old.mark.unwrap()), "the new letter").await;
        assert!(matches!(result, Err(Error::Unreachable(_))), "{result:?}");
        assert_eq!(place.on_server("/Letter.txt").await, "the old letter");
    }
}

#[tokio::test]
async fn a_full_server_says_so_and_keeps_the_old_file() {
    for start in KINDS {
        let place = place(start).await;
        let old = place.write("/Letter.txt", &Expect::Absent, "old").await.unwrap();
        place.server.control.fail([Fault::Refused(507)]);
        assert_eq!(place.write("/Letter.txt", &Expect::Same(old.mark.unwrap()), "new").await, Err(Error::Full));
        assert_eq!(place.on_server("/Letter.txt").await, "old");
        place.server.control.fail([Fault::Refused(403)]);
        assert!(matches!(place.write("/Other.txt", &Expect::Absent, "new").await, Err(Error::Refused(_))));
        assert_eq!(place.names().await, ["/Letter.txt"]);
    }
}

#[tokio::test]
async fn a_change_during_the_upload_is_noticed() {
    for start in KINDS {
        let place = place(start).await;
        // Nothing but the server itself is fast enough to do this in between.
        place.write("/Letter.txt", &Expect::Absent, "from somebody else").await.unwrap();
        let mut all = place.server.control.all().into_iter();
        let of_the_vault = |path: &str| path.ends_with(".cryptomator") || path.ends_with("/dirid.c9r");
        let (path, other) = all.find(|(path, content)| content.is_some() && !of_the_vault(path)).unwrap();
        place.somebody_else_writes("/Letter.txt", "old").await;
        let old = place.storage.look("/Letter.txt", false).await.unwrap();
        let big = Source::bytes(vec![7; 40 << 20]);
        let (expect, progress) = (Expect::Same(old.mark.unwrap()), Progress::default());
        let upload = place.storage.replace("/Letter.txt", &expect, &big, &progress);
        let other = async {
            while progress.bytes() == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            place.server.control.write(&path, other.unwrap());
        };
        let (result, ()) = tokio::join!(upload, other);
        assert_eq!(result, Err(Error::Changed));
        assert!((40 << 20..41 << 20).contains(&progress.bytes()));
        assert_eq!(place.on_server("/Letter.txt").await, "from somebody else");
        assert_eq!(place.names().await, ["/Letter.txt"]);
    }
}

#[tokio::test]
async fn nextcloud_keeps_the_time_and_is_asked_in_one_step() {
    let place = place(("/remote.php/dav", PLAIN)).await;
    assert_eq!(place.storage.guard(), Guard::Server);
    let mut source = Source::bytes("content");
    source.modified = Some(UNIX_EPOCH + Duration::from_secs(1_000_000_000));
    let entry = place.storage.replace("/Old.txt", &Expect::Absent, &source, &Progress::default()).await.unwrap();
    assert_eq!(entry.modified, source.modified);
    assert_eq!(place.server.control.changed(), ["PUT /remote.php/dav/Old.txt"]);
}

#[tokio::test]
async fn a_reader_never_mixes_two_versions() {
    for (weak, format) in [false, true].into_iter().flat_map(|weak| FORMATS.map(|format| (weak, format))) {
        let place = place(("", format)).await;
        if weak {
            place.server.control.only_weak_marks();
        }
        let first = place.write("/Letter.txt", &Expect::Absent, &"a".repeat(3 << 20)).await.unwrap();
        let mut reader = place.storage.open("/Letter.txt", first.size, first.mark.clone());
        assert_eq!(reader.read(0..3).await.unwrap(), "aaa");
        place.somebody_else_writes("/Letter.txt", &"b".repeat(3 << 20)).await;
        let answer = reader.read((2 << 20)..(2 << 20) + 3).await;
        assert_eq!(answer, Err(Error::Changed), "weak: {weak}, format: {format}");
    }
}

#[tokio::test]
async fn names_that_only_mountli_needs_are_hidden() {
    let place = place(("", PLAIN)).await;
    let name = |start: &str, hours: u64| {
        let time = SystemTime::now() - Duration::from_secs(hours * 3600);
        format!("{start}{:x}-1-1", time.duration_since(UNIX_EPOCH).unwrap().as_nanos())
    };
    let (new, old) = (name(".mountli-", 1), name(".mountli-", 72));
    let (away, lost) = (name(AWAY, 0), name(AWAY, 72));
    for name in ["Letter.txt", ".mountli-abc", &new, &old, &away, &lost] {
        place.server.control.write(&format!("/{name}"), "text");
    }
    let names: Vec<_> = place.storage.list("/").await.unwrap().into_iter().map(|entry| entry.name).collect();
    // Whoever moved the file away did not come back. It is the only copy, so somebody has to see it.
    assert_eq!(names, [lost.as_str(), "Letter.txt"]);
    place.storage.sweep().await;
    let left: Vec<_> = place.server.control.all().into_keys().collect();
    assert!(!left.contains(&format!("/{old}")), "nobody works on this one any more");
    assert_eq!(left.len(), 5, "{left:?}");
}
