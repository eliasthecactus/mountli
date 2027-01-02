#![allow(clippy::unwrap_used)]

use futures_util::StreamExt;
use mountli_storage::{Error, Expect, Mark, Progress, Provider, Secrets, Source, Storage, Target};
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

/// Anna has moved the document away while the laptop of Ben was asleep. Nobody may find an empty one in its place.
#[tokio::test]
async fn a_lock_leaves_no_empty_file_behind() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Plan.docx", "one");
    server.control.know_locks_and_make_empty_files();
    let storage = connect(&server, "");
    storage.lock("/Plan.docx").await.unwrap().unwrap();
    server.control.release("/Plan.docx");
    server.control.remove("/Plan.docx");
    assert_eq!(storage.lock("/Plan.docx").await, Err(Error::Absent));
    assert!(server.control.all().is_empty() && server.control.locked().is_empty());
    assert_eq!(storage.lock_of("/Plan.docx"), None);
}

/// The server is gone in the moment in which the empty file should go. It goes the next time, and a file that somebody
/// has filled in the meantime stays.
#[tokio::test]
async fn an_empty_file_goes_later_if_the_server_has_a_problem() {
    for filled in [false, true] {
        let server = TestServer::empty().unwrap();
        server.control.know_locks_and_make_empty_files();
        let storage = connect(&server, "");
        server.control.fail([Fault::Refused(503)]);
        assert!(matches!(storage.lock("/Plan.docx").await, Err(Error::Unreachable(_))));
        assert_eq!(server.control.read("/Plan.docx").unwrap(), "");
        if filled {
            server.control.write("/Plan.docx", "from somebody else");
        }
        tokio::time::sleep(std::time::Duration::from_millis(3_100)).await;
        storage.unlock("/Plan.docx").await.unwrap();
        assert_eq!(server.control.all().len(), usize::from(filled));
        assert!(server.control.locked().is_empty());
    }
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

/// A Nextcloud gives a file another mark with every lock. Nobody has changed the content, so nobody may be in conflict.
#[tokio::test]
async fn a_lock_is_no_new_version() {
    let server = TestServer::empty().unwrap();
    let folder = "/remote.php/dav/files/ben";
    for part in ["/remote.php", "/remote.php/dav", "/remote.php/dav/files", folder] {
        server.control.create_folder(part);
    }
    let file = format!("{folder}/a.docx");
    server.control.write(&file, "one");
    server.control.know_locks();
    let storage = connect(&server, folder);
    let replace = async |mark: &Mark, content: &str| {
        let source = Source::bytes(content.to_owned());
        let entry = storage.replace("/a.docx", &Expect::Same(mark.clone()), &source, &Progress::default()).await?;
        Ok::<_, Error>(entry.mark.unwrap())
    };

    // Opened, saved twice, and closed: with what was known before, every time.
    let first = storage.list("/").await.unwrap().remove(0).mark.unwrap();
    storage.lock("/a.docx").await.unwrap().unwrap();
    let second = replace(&first, "two").await.unwrap();
    let third = replace(&second, "six").await.unwrap();
    storage.unlock("/a.docx").await.unwrap();
    let now = storage.look("/a.docx", false).await.unwrap().mark.unwrap();
    assert!(now.renews(&third) && now.same(&third) && !now.same(&second));

    // Somebody else has it open for a while. Reading goes on, and so does a change that waited.
    server.control.take(&file, "Anna");
    let pieces = storage.stream("/a.docx", 0..3, Some(&third)).await.unwrap();
    assert_eq!(pieces.map(Result::unwrap).collect::<Vec<_>>().await.concat(), b"six");
    server.control.release(&file);
    let fourth = replace(&third, "ten").await.unwrap();

    // Somebody has really changed it, and it has the same size.
    server.control.write(&file, "old");
    assert_eq!(replace(&fourth, "new").await, Err(Error::Changed));
    assert!(matches!(storage.stream("/a.docx", 0..3, Some(&fourth)).await, Err(Error::Changed)));
    assert_eq!(storage.delete_file("/a.docx", Some(&fourth)).await, Err(Error::Changed));
    server.control.take(&file, "Anna");
    server.control.release(&file);
    assert_eq!(replace(&fourth, "new").await, Err(Error::Changed));
    assert_eq!(server.control.read(&file).unwrap(), "old");
}
