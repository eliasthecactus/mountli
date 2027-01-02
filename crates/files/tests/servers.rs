//! What the storage tests cannot show about real servers. Runs with them, see `crates/storage/tests/servers.sh`.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use mountli_files::{Files, Options};
use mountli_storage::{Error, Expect, Progress, Secrets, Source, Storage, Target};
use serde::Deserialize;

#[derive(Deserialize)]
struct Server {
    name: String,
    #[serde(flatten)]
    target: Target,
    secrets: Secrets,
}

const MANY: usize = 60;

fn start(dir: &std::path::Path, storage: &Storage) -> Files {
    let (quiet, fresh) = (Duration::from_millis(40), Duration::ZERO);
    let options = Options { quiet, fresh, ask_above: usize::MAX, ..Options::default() };
    let begun = Instant::now();
    loop {
        match Files::open(dir, storage.clone(), options.clone()) {
            Ok(files) => return files,
            Err(error) => assert!(begun.elapsed() < Duration::from_secs(20), "the old one never ended: {error}"),
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Without real folders, every file moves by itself. The program ends somewhere in the middle and starts again.
async fn a_folder_arrives_completely(server: &Server, storage: &Storage, top: &str, stop: Duration) {
    storage.create_folder(&format!("/{top}")).await.unwrap();
    for number in 0..MANY {
        let (path, content) = (format!("/{top}/Old/{}/{number}.txt", number % 3), number.to_string().into_bytes());
        storage.replace(&path, &Expect::Absent, &Source::bytes(content), &Progress::default()).await.unwrap();
    }
    let dir = tempfile::tempdir().unwrap();
    let files = start(dir.path(), storage);
    let (around, old) =
        (files.at(&format!("/{top}")).await.unwrap().id, files.at(&format!("/{top}/Old")).await.unwrap());
    for folder in files.list(old.id).await.unwrap() {
        assert_eq!(files.list(folder.id).await.unwrap().len(), MANY / 3);
    }
    files.rename(old.id, around, "New", true).unwrap();
    tokio::time::sleep(stop).await;
    drop(files);

    let files = start(dir.path(), storage);
    let begun = Instant::now();
    while !matches!(tokio::time::timeout(Duration::from_secs(1), files.finished()).await, Ok(Ok(()))) {
        assert!(begun.elapsed() < Duration::from_secs(60), "{}: {:?}", server.name, files.status());
        files.list(around).await.unwrap();
        files.wake();
    }
    let found = files.list(around).await.unwrap();
    let names: Vec<_> = found.iter().map(|item| item.name.as_str()).collect();
    assert_eq!(names, ["New"], "{} after {stop:?}", server.name);
    let there: Vec<_> = storage.list(&format!("/{top}")).await.unwrap().into_iter().map(|entry| entry.name).collect();
    assert_eq!(there, ["New"], "{} after {stop:?}", server.name);
    for number in 0..MANY {
        let path = format!("/{top}/New/{}/{number}.txt", number % 3);
        let entry = storage.look(&path, false).await.unwrap();
        let content = storage.open(&path, entry.size, entry.mark).read(0..entry.size).await.unwrap();
        assert_eq!(content, number.to_string().as_bytes(), "{path}");
    }
}

fn servers() -> Vec<Server> {
    let list = std::env::var("MOUNTLI_TEST_SERVERS").expect("MOUNTLI_TEST_SERVERS, see servers.sh");
    serde_json::from_slice(&std::fs::read(list).unwrap()).unwrap()
}

/// Somebody else has put links into a shared folder, see `links.sh` of the storage. Before a folder is deleted, it gets
/// another name, and neither of the two may touch what a link leads to.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs servers, see servers.sh"]
async fn a_deletion_stays_in_its_folder() {
    for mut server in servers() {
        let mut storage = Storage::new(&server.target, &server.secrets).unwrap();
        if let Err(Error::Fingerprint(found)) = storage.list("/").await {
            server.target.options.insert("fingerprint".to_owned(), found);
            storage = Storage::new(&server.target, &server.secrets).unwrap();
        }
        let name = format!("{} with the app", server.name);
        let top = format!("/Links of {name}");
        if storage.look(&top, true).await == Err(Error::Absent) {
            continue;
        }
        let dir = tempfile::tempdir().unwrap();
        let files = start(dir.path(), &storage);
        let all = files.list(files.at(&top).await.unwrap().id).await.unwrap();
        for item in all.iter().filter(|item| !["Other", "Empty"].contains(&item.name.as_str())) {
            let path = format!("{top}/{}", item.name);
            if item.folder {
                files.list(item.id).await.unwrap();
            }
            let before = files.status().unwrap();
            files.remove(item.id, true).unwrap();
            let begun = Instant::now();
            let gone = loop {
                files.wake();
                let status = files.status().unwrap();
                if status.problems.len() > before.problems.len() {
                    break false;
                }
                let waits = status.waiting_changes > before.waiting_changes;
                if !waits && storage.look(&path, item.folder).await == Err(Error::Absent) {
                    break true;
                }
                assert!(begun.elapsed() < Duration::from_secs(40), "{path}: {status:?}");
                tokio::time::sleep(Duration::from_millis(50)).await;
            };
            println!("{name}: {} {}", item.name, if gone { "is gone" } else { "stays" });
            for other in ["Other/File.txt", "Other/Deep/File.txt", "Empty"] {
                let other = format!("{top}/{other}");
                let found = storage.look(&other, other.ends_with("Empty")).await;
                assert!(found.is_ok(), "{other} after {path}: {found:?}");
            }
            assert!(storage.look(&format!("/Stays of {name}.txt"), false).await.is_ok(), "the top after {path}");
            // What the server does not show is only noticed at the end, when the folder has its other name.
            let hidden = name.contains("ProFTPD") || item.name == "To nowhere";
            assert!(gone || hidden || storage.look(&path, item.folder).await.is_ok(), "{path} has lost its name");
            assert!(gone || !name.contains("SSH"), "{path}");
        }
        println!("{}: fine", server.name);
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs servers, see servers.sh"]
async fn a_folder_moves_although_the_program_ends() {
    for server in servers() {
        let storage = Storage::new(&server.target, &server.secrets).unwrap();
        if storage.moves_folders() {
            continue;
        }
        for stop in [0, 60, 90, 120, 150, 180, 210, 300, 500, 900] {
            let top = format!("moves {} {stop}", std::process::id());
            a_folder_arrives_completely(&server, &storage, &top, Duration::from_millis(stop)).await;
            storage.delete_folder(&format!("/{top}")).await.unwrap();
        }
        println!("{}: fine", server.name);
    }
}
