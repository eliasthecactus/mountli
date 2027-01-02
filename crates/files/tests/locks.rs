//! Documents that somebody has open, here or somewhere else.
#![allow(clippy::unwrap_used)]

mod common;

use std::{fs, time::Duration, time::Instant};

use common::{device, device_on, device_with, on_server, quick, storage, texts};
use mountli_files::{Files, Options};
use mountli_storage::{Error, Provider, Secrets, Storage, Target};
use mountli_testserver::TestServer;

const DOCUMENT: &str = "/Meeting notes.docx";

fn server() -> TestServer {
    let server = TestServer::empty().unwrap();
    server.control.write(DOCUMENT, "one");
    server.control.know_locks();
    server
}

async fn soon(what: &str, mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(20), "{what}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn a_document_that_is_open_here_is_locked_for_others() {
    let server = server();
    let device = device(&server);
    device.names("/").await;
    device.write("/~$eting notes.docx", "anna").await.unwrap();
    soon("it is locked", || server.control.locked().len() == 1).await;
    for content in ["two", "three"] {
        // Word writes the new version next to the old one, and then they swap their names.
        device.write("/~WRD0001.tmp", content).await.unwrap();
        device.rename(DOCUMENT, "/~WRL0001.tmp").await.unwrap();
        // On a slow device, the old version may already have its other name on the server by then.
        if content == "three" {
            device.finish().await;
        }
        device.rename("/~WRD0001.tmp", DOCUMENT).await.unwrap();
        device.remove("/~WRL0001.tmp").await.unwrap();
        device.finish().await;
        assert_eq!(on_server(&server), texts(&[(DOCUMENT, content)]));
        soon("it is locked again", || server.control.locked() == [(DOCUMENT.to_owned(), String::new())]).await;
    }
    device.remove("/~$eting notes.docx").await.unwrap();
    soon("it is free", || server.control.locked().is_empty()).await;
    soon("nothing is left to give back", || !device.files.dir().join("locks.json").exists()).await;
}

#[tokio::test]
async fn a_lock_is_given_back_after_a_restart() {
    let server = server();
    let device = device(&server);
    device.names("/").await;
    let sign = "/.~lock.Meeting notes.docx#";
    device.write(sign, "anna").await.unwrap();
    soon("it is locked", || device.files.dir().join("locks.json").exists()).await;
    let device = device.restart_with(storage(&server, false)).await;
    // It is still open, and this device can still save it.
    device.write(DOCUMENT, "two").await.unwrap();
    device.finish().await;
    device.files.set_storage(storage(&server, false));
    device.write(DOCUMENT, "three").await.unwrap();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[(DOCUMENT, "three")]));
    device.remove(sign).await.unwrap();
    soon("it is free", || server.control.locked().is_empty()).await;
}

#[tokio::test]
async fn what_others_have_open_can_only_be_read() {
    let server = server();
    server.control.take(DOCUMENT, "Anna");
    let device = device_with(&server, false, Options { fresh: Duration::ZERO, ..quick() });
    let before = device.files.latest().unwrap();
    let item = device.files.at(DOCUMENT).await.unwrap();
    assert_eq!(item.taken.as_deref(), Some("Anna"));
    assert_eq!(device.read(DOCUMENT).await.unwrap(), "one");
    assert_eq!(device.files.open_file(item.id, true).map(drop), Err(Error::Locked("Anna".to_owned())));
    assert!(device.files.latest().unwrap() > before);

    let before = device.files.latest().unwrap();
    server.control.release(DOCUMENT);
    assert_eq!(device.files.at(DOCUMENT).await.unwrap().taken, None);
    assert!(device.files.latest().unwrap() > before, "a system with a list of its own hears about it");
    device.write(DOCUMENT, "two").await.unwrap();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[(DOCUMENT, "two")]));
}

#[tokio::test]
async fn a_change_waits_until_the_document_is_free() {
    let server = server();
    let device = device(&server);
    device.names("/").await;
    device.write("/~$eting notes.docx", "ben").await.unwrap();
    soon("it is locked", || server.control.locked().len() == 1).await;
    // The lock has run out while this device was asleep, and somebody else was faster.
    server.control.take(DOCUMENT, "Anna");
    device.write(DOCUMENT, "two").await.unwrap();
    device.write("/Other.txt", "x").await.unwrap();
    soon("the reason is known", || !device.files.status().unwrap().problems.is_empty()).await;
    let status = device.files.status().unwrap();
    assert_eq!(status.problems, [(DOCUMENT.to_owned(), "Anna has this file open.".to_owned())]);
    soon("nothing else waits for it", || server.control.read("/Other.txt").is_some()).await;
    assert_eq!(server.control.read(DOCUMENT).unwrap(), "one");

    server.control.release(DOCUMENT);
    device.files.wake();
    device.finish().await;
    assert_eq!(server.control.read(DOCUMENT).unwrap(), "two");
    assert_eq!(device.files.status().unwrap().problems, []);
}

#[tokio::test]
async fn somebody_who_is_second_hears_about_it() {
    let server = server();
    let device = device(&server);
    device.names("/").await;
    server.control.take(DOCUMENT, "Anna");
    device.write("/~$eting notes.docx", "ben").await.unwrap();
    soon("it is known", || !device.files.status().unwrap().shared.is_empty()).await;
    assert_eq!(device.files.status().unwrap().shared, [(DOCUMENT.to_owned(), "Anna".to_owned())]);
    // Whoever has it open already goes on. Then there are two versions.
    assert_eq!(device.files.about(device.files.at(DOCUMENT).await.unwrap().id).unwrap().taken, None);
    device.remove("/~$eting notes.docx").await.unwrap();
    soon("it is over", || device.files.status().unwrap().shared.is_empty()).await;
    assert_eq!(server.control.locked(), [(DOCUMENT.to_owned(), "Anna".to_owned())]);
}

/// Finder and Windows keep such a sign to themselves, so Mountli has to look whether it is still there.
#[tokio::test]
async fn a_sign_in_the_folder_of_the_system_counts_as_well() {
    let server = server();
    server.control.create_folder("/Work");
    server.control.write("/Work/Plan.docx", "one");
    let device = device_with(&server, false, Options { system_keeps: true, ..quick() });
    device.names("/").await;
    device.names("/Work").await;
    let top = tempfile::tempdir().unwrap();
    fs::create_dir(top.path().join("Work")).unwrap();
    let sign = top.path().join("Work/~$Plan.docx");
    fs::write(&sign, "anna").unwrap();
    device.files.shown_at(top.path().to_owned());
    let folder = device.files.at("/Work").await.unwrap().id;
    device.files.sign(folder, "~$Plan.docx");
    device.files.sign(folder, "~$Plan.docx");
    device.files.sign(Files::ROOT, "Plan.docx");
    soon("it is locked", || server.control.locked().len() == 1).await;
    fs::remove_file(sign).unwrap();
    soon("it is free", || server.control.locked().is_empty()).await;
}

/// A Nextcloud gives a document another mark with every lock. A lock of this device must not look like the change of
/// somebody else, and the lock of somebody else not like a new version.
#[tokio::test]
async fn a_lock_makes_no_second_version() {
    let server = TestServer::empty().unwrap();
    let top = "/remote.php/dav/files/ben";
    for part in ["/remote.php", "/remote.php/dav", "/remote.php/dav/files", top] {
        server.control.create_folder(part);
    }
    let there = format!("{top}{DOCUMENT}");
    server.control.write(&there, "one");
    server.control.know_locks();
    let target = Target::new(Provider::WebDav, &[("address", &format!("{}{top}", server.address())), ("user", "ben")]);
    let device = device_on(&server, Storage::new(&target, &Secrets::default()).unwrap(), quick());
    assert_eq!(device.read(DOCUMENT).await.unwrap(), "one");
    let sign = "/~$eting notes.docx";
    for content in ["two", "three", "four"] {
        device.write(sign, "ben").await.unwrap();
        soon("it is locked", || server.control.locked().len() == 1).await;
        device.write(DOCUMENT, content).await.unwrap();
        device.remove(sign).await.unwrap();
        soon("it is free", || server.control.locked().is_empty()).await;
        device.finish().await;
        assert_eq!(server.control.read(&there).unwrap(), content);
    }
    assert_eq!(device.names("/").await, ["Meeting notes.docx"]);

    // What is here already is not loaded again only because somebody else opens it.
    let before = server.control.asked(&there).len();
    server.control.take(&there, "Anna");
    soon("it is known", || device.files.status().unwrap().problems.is_empty()).await;
    assert_eq!(device.files.at(DOCUMENT).await.unwrap().taken.as_deref(), Some("Anna"));
    server.control.release(&there);
    assert_eq!(device.read(DOCUMENT).await.unwrap(), "four");
    assert_eq!(server.control.asked(&there).len(), before);
    device.write(DOCUMENT, "five").await.unwrap();
    device.finish().await;
    assert_eq!(server.control.read(&there).unwrap(), "five");
    assert_eq!(device.names("/").await, ["Meeting notes.docx"]);
}
