#![allow(clippy::unwrap_used)]

use mountli_storage::{Error, Expect, Progress, Provider, Secrets, Source, Storage, Target};
use mountli_testserver::{Fault, TestServer};

fn connect(server: &TestServer, folder: &str) -> Storage {
    let address = format!("{}{folder}", server.address());
    Storage::new(&Target::new(Provider::WebDav, &[("address", &address), ("user", "ben")]), &Secrets::default())
        .unwrap()
}

async fn save(storage: &Storage, file: &str, content: &str) -> Result<(), Error> {
    let mark = storage.look(file, false).await?.mark.unwrap();
    let source = Source::bytes(content.to_owned());
    storage.replace(file, &Expect::Same(mark), &source, &Progress::default()).await.map(drop)
}

/// Once as a server where the new file takes the place of the old one, and once as one that takes it directly.
#[tokio::test]
async fn a_lock_keeps_others_out_and_not_this_device() {
    for folder in ["", "/remote.php/dav/files/ben"] {
        let server = TestServer::empty().unwrap();
        for part in ["/remote.php", "/remote.php/dav", "/remote.php/dav/files", "/remote.php/dav/files/ben"] {
            server.control.create_folder(part);
        }
        let file = format!("{folder}/A & B.docx");
        server.control.write(&file, "one");
        server.control.know_locks();
        let (mine, other) = (connect(&server, folder), connect(&server, folder));
        let name = "/A & B.docx";

        let token = mine.lock(name).await.unwrap().unwrap();
        assert_eq!(server.control.locked(), [(file.clone(), "ben".to_owned())]);
        assert_eq!(mine.lock(name).await.unwrap(), Some(token), "the same lock lasts longer");
        assert_eq!(mine.taken("/").await.unwrap().len(), 0, "the own one is no news");
        let taken = other.taken("/").await.unwrap();
        assert_eq!(taken.into_iter().collect::<Vec<_>>(), [("A & B.docx".to_owned(), "ben".to_owned())]);

        assert_eq!(save(&other, name, "theirs").await, Err(Error::Locked("ben".to_owned())));
        assert_eq!(other.lock(name).await, Err(Error::Locked("ben".to_owned())));
        assert_eq!(other.rename(name, "/C.docx", false).await, Err(Error::Locked("ben".to_owned())));
        assert_eq!(other.delete_file(name, None).await, Err(Error::Locked("ben".to_owned())));
        assert_eq!(server.control.read(&file).unwrap(), "one");

        for content in ["two", "three"] {
            save(&mine, name, content).await.unwrap();
            assert_eq!(server.control.read(&file).unwrap(), content);
            assert_eq!(server.control.locked().len(), 1, "{folder}: still locked after a save");
        }
        mine.unlock(name).await.unwrap();
        assert_eq!(server.control.locked(), []);
        save(&other, name, "four").await.unwrap();

        // Whoever moves or deletes a file does not need its lock any more.
        mine.lock(name).await.unwrap();
        mine.rename(name, "/C.docx", false).await.unwrap();
        mine.lock("/C.docx").await.unwrap();
        mine.delete_file("/C.docx", None).await.unwrap();
        assert_eq!(server.control.locked(), []);
    }
}

#[tokio::test]
async fn a_server_without_locks_is_fine() {
    let server = TestServer::empty().unwrap();
    server.control.write("/a.docx", "one");
    let storage = connect(&server, "");
    assert_eq!(storage.lock("/a.docx").await, Ok(None));
    assert!(storage.taken("/").await.unwrap().is_empty());
    storage.unlock("/a.docx").await.unwrap();
    save(&storage, "/a.docx", "two").await.unwrap();
}

#[tokio::test]
async fn a_lock_that_the_server_has_forgotten_is_taken_again() {
    let server = TestServer::empty().unwrap();
    server.control.write("/a.docx", "one");
    server.control.know_locks();
    let storage = connect(&server, "");
    let first = storage.lock("/a.docx").await.unwrap();
    server.control.release("/a.docx");
    let second = storage.lock("/a.docx").await.unwrap();
    assert!(second.is_some() && first != second);
    // After a start, the secret comes from the disk.
    let later = connect(&server, "");
    later.remember_lock("/a.docx", &second.unwrap());
    save(&later, "/a.docx", "two").await.unwrap();
    assert_eq!(storage.lock("/gone.docx").await, Err(Error::Absent));

    // While it was asleep, the lock has run out. That is no reason for a second version.
    server.control.release("/a.docx");
    save(&storage, "/a.docx", "three").await.unwrap();
    later.lock("/a.docx").await.unwrap();
    server.control.take("/a.docx", "Anna");
    assert_eq!(save(&later, "/a.docx", "four").await, Err(Error::Locked("Anna".to_owned())));
    assert_eq!(server.control.read("/a.docx").unwrap(), "three");
}

#[tokio::test]
async fn a_locked_file_says_nothing_about_the_server() {
    let server = TestServer::empty().unwrap();
    server.control.write("/a.txt", "one");
    let storage = connect(&server, "");
    server.control.fail([Fault::Refused(423)]);
    assert_eq!(save(&storage, "/a.txt", "two").await, Err(Error::Locked(String::new())));
    assert_eq!(Error::Locked(String::new()).to_string(), "Somebody else has this file open.");
    assert_eq!(Error::Locked("Anna".to_owned()).to_string(), "Anna has this file open.");
}
