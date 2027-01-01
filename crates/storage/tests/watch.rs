//! Servers that say when somebody has changed something.
#![allow(clippy::unwrap_used)]

use std::time::Duration;

use mountli_storage::{
    Expect, Heard, Progress, Provider, Secrets, Source, Storage, Target, Watch,
    oauth::{Access, Service},
};
use mountli_testserver::{
    TestServer,
    accounts::Accounts,
    drives::{DEEP, FOLDER},
};
use tokio::time::timeout;

const PAUSE: Duration = Duration::from_millis(20);

fn webdav(server: &TestServer, folder: &str) -> Storage {
    let address = format!("{}{folder}", server.address());
    let mut secrets = Secrets::default();
    secrets.0.insert("password".to_owned(), "public".to_owned());
    Storage::new(&Target::new(Provider::WebDav, &[("address", &address), ("user", "anna")]), &secrets).unwrap()
}

/// Nothing happens for a moment, and then something does.
async fn hears(watch: &mut Watch, change: impl AsyncFnOnce()) -> Heard {
    assert!(timeout(PAUSE * 10, watch.next(PAUSE)).await.is_err(), "{watch:?} hears things that nobody did");
    change().await;
    timeout(Duration::from_secs(10), watch.next(PAUSE)).await.unwrap().unwrap()
}

#[tokio::test]
async fn a_cloud_says_it_at_once() {
    let server = TestServer::empty().unwrap();
    server.control.start_push();
    let files = "/remote.php/dav/files/ben";
    server.control.create_folder(files);
    let storage = webdav(&server, files);
    let mut watch = storage.watch().await.unwrap().unwrap();
    assert_eq!(format!("{watch:?}"), "Push");
    assert!(!watch.exact());
    for _ in 0..2 {
        assert_eq!(hears(&mut watch, async || assert_eq!(server.control.push(), 1)).await, Heard::Somewhere);
    }
    server.control.end_push();
    assert!(timeout(Duration::from_secs(5), watch.next(PAUSE)).await.unwrap().is_err());
}

#[tokio::test]
async fn a_cloud_without_that_has_a_mark_for_everything() {
    let server = TestServer::empty().unwrap();
    let files = "/remote.php/dav/files/ben";
    for folder in ["", "/Work", "/Work/Deep"] {
        server.control.create_folder(&format!("{files}{folder}"));
    }
    let mut watch = webdav(&server, files).watch().await.unwrap().unwrap();
    assert_eq!(format!("{watch:?}"), "Top");
    let change = async || server.control.write(&format!("{files}/Work/Deep/a.txt"), "a");
    assert_eq!(hears(&mut watch, change).await, Heard::Somewhere);
    assert_eq!(hears(&mut watch, async || server.control.remove(&format!("{files}/Work"))).await, Heard::Somewhere);
}

#[tokio::test]
async fn other_servers_say_nothing() {
    let server = TestServer::empty().unwrap();
    assert!(webdav(&server, "/").watch().await.unwrap().is_none());
}

#[tokio::test]
async fn the_big_services_have_a_list_of_everything() {
    for provider in [Provider::Dropbox, Provider::GoogleDrive, Provider::OneDrive] {
        for folder in ["", FOLDER] {
            let accounts = Accounts::start().unwrap();
            let mut service = Service::of(provider).unwrap();
            service.keys = format!("{}/keys", accounts.address());
            service.files = Some(accounts.address());
            let mut secrets = Secrets::default();
            secrets.0.insert("refresh".to_owned(), accounts.sign_in());
            let target = Target::new(provider, &[("client", "mountli"), ("folder", folder)]);
            let access = Access { service: Some(service), ..Access::default() };
            let storage = Storage::with(&target, &secrets, &access).unwrap();
            let mut watch = storage.watch().await.unwrap().unwrap();
            let save = async || {
                let file = if folder.is_empty() { "/Letter.txt".to_owned() } else { format!("/{DEEP}") };
                for text in ["one", "two"] {
                    let mark = storage.look(&file, false).await.unwrap().mark.unwrap();
                    let (source, progress) = (Source::bytes(text), Progress::default());
                    storage.replace(&file, &Expect::Same(mark), &source, &progress).await.unwrap();
                }
            };
            let heard = hears(&mut watch, save).await;
            match provider {
                Provider::Dropbox => {
                    assert!(watch.exact());
                    // The other letter is outside of this location.
                    let all = if folder.is_empty() {
                        vec!["/".to_owned(), format!("/{FOLDER}")]
                    } else {
                        vec!["/".to_owned()]
                    };
                    assert_eq!(heard, Heard::Folders(all.into_iter().collect()), "{:?}", accounts.asked());
                }
                _ => assert_eq!(heard, Heard::Somewhere, "{provider:?}: {:?}", accounts.asked()),
            }
        }
    }
}
