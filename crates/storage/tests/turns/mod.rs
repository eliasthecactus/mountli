//! Two programs work on the same encrypted folder in turns. What both of them should see, and what Mountli does.
#![allow(dead_code)]

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use mountli_storage::{Error, Expect, Progress, Source, Storage};
use mountli_testserver::TestServer;
use sha2::{Digest, Sha256};

pub enum Step {
    Folder(String),
    /// With this size, and this number for its content. Replaces what is there.
    File(String, usize, u8),
    Move(String, String),
    Delete(String),
}

/// The same bytes as in vault/Check.java.
pub fn content(size: usize, seed: u8) -> Vec<u8> {
    (0..size).map(|at| (at * 31 + (at >> 8) + usize::from(seed)) as u8).collect()
}

/// What should be there, by path. A folder has no content.
#[derive(Default)]
pub struct Expected {
    pub all: BTreeMap<String, Option<Vec<u8>>>,
    /// Cryptomator writes accents in the short way, whatever it is asked for. rclone does not touch them.
    pub short_accents: bool,
}

impl Expected {
    pub fn take(&mut self, steps: &[Step]) {
        let short = self.short_accents;
        let usual = |path: &str| if short { path.replace("u\u{308}", "ü") } else { path.to_owned() };
        for step in steps {
            match step {
                Step::Folder(path) => drop(self.all.insert(usual(path), None)),
                Step::File(path, size, seed) => drop(self.all.insert(usual(path), Some(content(*size, *seed)))),
                Step::Move(from, to) => {
                    for (path, content) in self.remove(&usual(from)) {
                        self.all.insert(format!("{}{path}", usual(to)), content);
                    }
                }
                Step::Delete(path) => drop(self.remove(&usual(path))),
            }
        }
    }

    /// Everything at this path and in it, with the rest of its path.
    fn remove(&mut self, path: &str) -> Vec<(String, Option<Vec<u8>>)> {
        let inside = format!("{path}/");
        let found: Vec<_> = self.all.keys().filter(|key| *key == path || key.starts_with(&inside)).cloned().collect();
        found.into_iter().map(|key| (key[path.len()..].to_owned(), self.all.remove(&key).unwrap())).collect()
    }

    pub fn lines(&self) -> BTreeSet<String> {
        let file = |path: &String, content: &Vec<u8>| {
            let sum: String = Sha256::digest(content).iter().map(|byte| format!("{byte:02x}")).collect();
            format!("{path}\t{}\t{sum}", content.len())
        };
        let lines = self.all.iter().map(|(path, content)| match content {
            Some(content) => file(path, content),
            None => format!("{path}\tfolder"),
        });
        lines.chain(["/\tfolder".to_owned()]).collect()
    }
}

/// Mountli takes the same steps.
pub async fn mountli(storage: &Storage, steps: &[Step]) {
    for step in steps {
        match step {
            Step::Folder(path) => storage.create_folder(path).await.unwrap(),
            Step::File(path, size, seed) => {
                let expect = match storage.look(path, false).await {
                    Ok(entry) => Expect::Same(entry.mark.unwrap()),
                    Err(error) => {
                        assert_eq!(error, Error::Absent);
                        Expect::Absent
                    }
                };
                let source = Source::bytes(content(*size, *seed));
                let entry = storage.replace(path, &expect, &source, &Progress::default()).await.unwrap();
                assert_eq!(entry.size, *size as u64);
            }
            Step::Move(from, to) => {
                let folder = storage.look(from, true).await.is_ok();
                storage.rename(from, to, folder).await.unwrap();
            }
            Step::Delete(path) => match storage.look(path, false).await {
                Ok(entry) => storage.delete_file(path, entry.mark.as_ref()).await.unwrap(),
                Err(_) => storage.delete_folder(path).await.unwrap(),
            },
        }
    }
}

/// Everything that Mountli sees.
pub async fn seen(storage: &Storage) -> BTreeSet<String> {
    let mut expected = Expected::default();
    let mut folders = vec![String::new()];
    while let Some(folder) = folders.pop() {
        for entry in storage.list(&format!("{folder}/")).await.unwrap() {
            let path = format!("{folder}/{}", entry.name);
            let content = if entry.folder {
                folders.push(path.clone());
                None
            } else {
                let mut reader = storage.open(&path, entry.size, entry.mark);
                Some(reader.read(0..entry.size).await.unwrap().to_vec())
            };
            expected.all.insert(path, content);
        }
    }
    expected.lines()
}

/// From the server of this test to the disk, where the library is.
pub fn to_disk(server: &TestServer, vault: &Path) {
    let _ = fs::remove_dir_all(vault);
    fs::create_dir(vault).unwrap();
    for (path, content) in server.control.all() {
        let path = vault.join(&path[1..]);
        match content {
            Some(content) => fs::write(path, content).unwrap(),
            None => fs::create_dir(path).unwrap(),
        }
    }
}

pub fn to_server(vault: &Path, server: &TestServer) {
    for path in server.control.all().into_keys().filter(|path| path.matches('/').count() == 1) {
        server.control.remove(&path);
    }
    let mut folders = vec![(vault.to_owned(), String::new())];
    while let Some((folder, name)) = folders.pop() {
        for file in fs::read_dir(folder).unwrap() {
            let file = file.unwrap();
            let path = format!("{name}/{}", file.file_name().to_str().unwrap());
            if file.file_type().unwrap().is_dir() {
                server.control.create_folder(&path);
                folders.push((file.path(), path));
            } else {
                server.control.write(&path, fs::read(file.path()).unwrap());
            }
        }
    }
}
