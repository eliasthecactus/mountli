//! What the storage tests cannot show about real servers. Runs with them, see `crates/storage/tests/servers.sh`.
#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use mountli_files::{Files, Options};
use mountli_storage::{Expect, Progress, Secrets, Source, Storage, Target};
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
    let options = Options { quiet: Duration::from_millis(40), fresh: Duration::ZERO, ..Options::default() };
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

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs servers, see servers.sh"]
async fn a_folder_moves_although_the_program_ends() {
    let list = std::env::var("MOUNTLI_TEST_SERVERS").expect("MOUNTLI_TEST_SERVERS, see servers.sh");
    let servers: Vec<Server> = serde_json::from_slice(&std::fs::read(list).unwrap()).unwrap();
    for server in servers {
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
