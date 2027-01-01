//! Everything that changes a file on a server, and everything that can go wrong with it.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use mountli_storage::{AWAY, Error, Expect, Guard, Progress, Provider, Result, Secrets, Source, Storage, Target};
use mountli_testserver::{Fault, TestServer};

/// Servers behave in two ways, and the address tells which: some take conditions, others need a file next to the old one.
const KINDS: [&str; 2] = ["", "/remote.php/dav"];

struct Place {
    server: TestServer,
    storage: Storage,
    start: &'static str,
}

fn place(start: &'static str) -> Place {
    let server = TestServer::empty().unwrap();
    for (end, _) in start.match_indices('/').skip(1).chain([(start.len(), "")]).filter(|(end, _)| *end > 0) {
        server.control.create_folder(&start[..end]);
    }
    let address = format!("{}{start}", server.address().trim_end_matches('/'));
    let storage = Storage::new(&Target::new(Provider::WebDav, &[("address", &address)]), &Secrets::default()).unwrap();
    Place { server, storage, start }
}

impl Place {
    fn on_server(&self, path: &str) -> Option<String> {
        let content = self.server.control.read(&format!("{}{path}", self.start))?;
        Some(String::from_utf8(content.to_vec()).unwrap())
    }

    async fn write(&self, path: &str, expect: &Expect, text: &str) -> Result<mountli_storage::Entry> {
        self.storage.replace(path, expect, &Source::bytes(text.to_owned()), &Progress::default()).await
    }

    /// Nothing unfinished may stay behind.
    fn names(&self) -> Vec<String> {
        let all = self.server.control.all().into_keys();
        all.filter_map(|path| path.strip_prefix(self.start).map(str::to_owned))
            .filter(|path| !path.is_empty())
            .collect()
    }
}

#[tokio::test]
async fn a_file_is_new_then_replaced_then_gone() {
    for start in KINDS {
        let place = place(start);
        place.storage.create_folder("/Notes & more").await.unwrap();
        let path = "/Notes & more/Grüsse 100%.txt";
        let first = place.write(path, &Expect::Absent, "one").await.unwrap();
        assert_eq!((first.name.as_str(), first.size), ("Grüsse 100%.txt", 3));
        let second = place.write(path, &Expect::Same(first.mark.clone().unwrap()), "second").await.unwrap();
        assert_eq!(place.on_server(path).unwrap(), "second");
        assert_ne!(first.mark, second.mark);
        let listed = place.storage.list("/Notes & more").await.unwrap();
        assert_eq!(listed[0].mark, second.mark);
        assert_eq!(place.names(), ["/Notes & more", path]);

        // An old mark neither replaces nor deletes.
        let old = first.mark.unwrap();
        assert_eq!(place.write(path, &Expect::Same(old.clone()), "third").await, Err(Error::Changed));
        assert_eq!(place.storage.delete_file(path, Some(&old)).await, Err(Error::Changed));
        assert_eq!(place.write(path, &Expect::Absent, "third").await, Err(Error::Exists));
        assert_eq!(place.on_server(path).unwrap(), "second");
        place.storage.delete_file(path, second.mark.as_ref()).await.unwrap();
        assert_eq!(place.write(path, &Expect::Same(old), "third").await, Err(Error::Absent));
        assert_eq!(place.names(), ["/Notes & more"]);
        place.storage.delete_folder("/Notes & more").await.unwrap();
        assert_eq!(place.names(), Vec::<String>::new());
    }
}

#[tokio::test]
async fn a_name_is_never_taken_from_somebody_else() {
    for start in KINDS {
        let place = place(start);
        place.write("/A.txt", &Expect::Absent, "a").await.unwrap();
        place.write("/B.txt", &Expect::Absent, "b").await.unwrap();
        assert_eq!(place.storage.rename("/A.txt", "/B.txt", false).await, Err(Error::Exists));
        place.storage.create_folder("/Old").await.unwrap();
        place.write("/Old/C.txt", &Expect::Absent, "c").await.unwrap();
        place.storage.rename("/Old", "/New", true).await.unwrap();
        place.storage.rename("/A.txt", "/New/A.txt", false).await.unwrap();
        assert_eq!(place.names(), ["/B.txt", "/New", "/New/A.txt", "/New/C.txt"]);
    }
}

#[tokio::test]
async fn half_a_file_never_replaces_the_old_one() {
    let place = place("");
    let old = place.write("/Letter.txt", &Expect::Absent, "the old letter").await.unwrap();
    place.server.control.fail([Fault::HalfAFile]);
    let result = place.write("/Letter.txt", &Expect::Same(old.mark.unwrap()), "the new letter").await;
    assert!(matches!(result, Err(Error::Unreachable(_))), "{result:?}");
    assert_eq!(place.on_server("/Letter.txt").unwrap(), "the old letter");
}

#[tokio::test]
async fn a_full_server_says_so_and_keeps_the_old_file() {
    for start in KINDS {
        let place = place(start);
        let old = place.write("/Letter.txt", &Expect::Absent, "old").await.unwrap();
        place.server.control.fail([Fault::Refused(507)]);
        assert_eq!(place.write("/Letter.txt", &Expect::Same(old.mark.unwrap()), "new").await, Err(Error::Full));
        assert_eq!(place.on_server("/Letter.txt").unwrap(), "old");
        place.server.control.fail([Fault::Refused(403)]);
        assert!(matches!(place.write("/Other.txt", &Expect::Absent, "new").await, Err(Error::Refused(_))));
        assert_eq!(place.names(), ["/Letter.txt"]);
    }
}

#[tokio::test]
async fn a_change_during_the_upload_is_noticed() {
    for start in KINDS {
        let place = place(start);
        let old = place.write("/Letter.txt", &Expect::Absent, "old").await.unwrap();
        let big = Source::bytes(vec![7; 40 << 20]);
        let (expect, progress) = (Expect::Same(old.mark.unwrap()), Progress::default());
        let upload = place.storage.replace("/Letter.txt", &expect, &big, &progress);
        let other = async {
            while progress.bytes() == 0 {
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            place.server.control.write(&format!("{start}/Letter.txt"), "from somebody else");
        };
        let (result, ()) = tokio::join!(upload, other);
        assert_eq!(result, Err(Error::Changed));
        assert_eq!(progress.bytes(), 40 << 20);
        assert_eq!(place.on_server("/Letter.txt").unwrap(), "from somebody else");
        assert_eq!(place.names(), ["/Letter.txt"]);
    }
}

#[tokio::test]
async fn nextcloud_keeps_the_time_and_is_asked_in_one_step() {
    let place = place("/remote.php/dav");
    assert_eq!(place.storage.guard(), Guard::Server);
    let mut source = Source::bytes("content");
    source.modified = Some(UNIX_EPOCH + Duration::from_secs(1_000_000_000));
    let entry = place.storage.replace("/Old.txt", &Expect::Absent, &source, &Progress::default()).await.unwrap();
    assert_eq!(entry.modified, source.modified);
    assert_eq!(place.server.control.changed(), ["PUT /remote.php/dav/Old.txt"]);
}

#[tokio::test]
async fn a_reader_never_mixes_two_versions() {
    for weak in [false, true] {
        let place = place("");
        if weak {
            place.server.control.only_weak_marks();
        }
        let first = place.write("/Letter.txt", &Expect::Absent, &"a".repeat(3 << 20)).await.unwrap();
        let mut reader = place.storage.open("/Letter.txt", first.size, first.mark.clone());
        assert_eq!(reader.read(0..3).await.unwrap(), "aaa");
        place.server.control.write("/Letter.txt", "b".repeat(3 << 20));
        assert_eq!(reader.read((2 << 20)..(2 << 20) + 3).await, Err(Error::Changed), "weak: {weak}");
    }
}

#[tokio::test]
async fn names_that_only_mountli_needs_are_hidden() {
    let place = place("");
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
    let left = place.names();
    assert!(!left.contains(&format!("/{old}")), "nobody works on this one any more");
    assert_eq!(left.len(), 5, "{left:?}");
}
