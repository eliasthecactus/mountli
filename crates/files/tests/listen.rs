//! Changes of others that arrive without anybody asking for them.
#![allow(clippy::unwrap_used)]

mod common;

use std::time::{Duration, Instant};

use common::{device_on, quick};
use mountli_files::{Change, Options};
use mountli_storage::{Provider, Secrets, Storage, Target};
use mountli_testserver::TestServer;

const FILES: &str = "/remote.php/dav/files/ben";

fn storage(server: &TestServer) -> Storage {
    let address = format!("{}{FILES}", server.address());
    Storage::new(&Target::new(Provider::WebDav, &[("address", &address), ("user", "ben")]), &Secrets::default())
        .unwrap()
}

#[tokio::test]
async fn others_are_seen_without_a_question() {
    for push in [false, true] {
        let server = TestServer::empty().unwrap();
        if push {
            server.control.start_push();
        }
        for folder in ["", "/Work", "/Work/Deep"] {
            server.control.create_folder(&format!("{FILES}{folder}"));
        }
        // With a push service, nobody asks from time to time.
        let ask = if push { Duration::from_secs(1_000) } else { Duration::from_millis(50) };
        let options = Options { system_keeps: true, ask, ..quick() };
        let device = device_on(&server, storage(&server), options);
        for folder in ["/", "/Work", "/Work/Deep"] {
            device.files.list(device.files.at(folder).await.unwrap().id).await.unwrap();
        }
        let start = Instant::now();
        while push && server.control.push() == 0 {
            assert!(start.elapsed() < Duration::from_secs(10), "it never listens");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let mut changes = device.files.changes();
        for name in ["one.txt", "two.txt"] {
            server.control.write(&format!("{FILES}/Work/Deep/{name}"), "x");
            server.control.push();
            let found = async {
                loop {
                    if matches!(changes.recv().await, Ok(Change::Name { name: found, .. }) if found == name) {
                        return;
                    }
                }
            };
            tokio::time::timeout(Duration::from_secs(10), found).await.unwrap_or_else(|_| panic!("{push} {name}"));
        }
        let listed = server.control.listed();
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert_eq!(server.control.listed(), listed, "nothing has happened, so nobody asks: {push}");

        // Somebody gives the location another password.
        device.files.set_storage(storage(&server));
        let start = Instant::now();
        while push && server.control.push() != 1 {
            assert!(start.elapsed() < Duration::from_secs(10), "it does not listen again");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}
