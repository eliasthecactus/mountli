#![allow(dead_code)]

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use mountli_files::{Files, Item, Options};
use mountli_storage::{Provider, Result, Secrets, Storage, Target};
use mountli_testserver::{Control, TestServer};
use tempfile::TempDir;

/// A device with its own data, and the server it talks to.
pub struct Device {
    pub files: Files,
    control: Arc<Control>,
    pub dir: TempDir,
    pub options: Options,
    storage: Storage,
}

/// Everything happens faster than in real life.
pub fn quick() -> Options {
    Options {
        quiet: Duration::from_millis(40),
        fresh: Duration::ZERO,
        ask: Duration::from_millis(50),
        ..Options::default()
    }
}

/// With `direct`, the server takes conditions, as Nextcloud does.
pub fn storage(server: &TestServer, direct: bool) -> Storage {
    storage_with(server, direct, Secrets::default())
}

/// The same, but everything on the server is encrypted. Somebody has to create the vault once.
pub fn encrypted(server: &TestServer, direct: bool) -> Storage {
    storage_with(server, direct, vault())
}

/// The same in the format of rclone.
pub fn encrypted_by_rclone(server: &TestServer, direct: bool) -> Storage {
    let mut secrets = vault();
    secrets.0.insert("vaultSalt".to_owned(), "a second public password".to_owned());
    storage_as(server, direct, secrets, "rclone")
}

/// The same for somebody who only knows the address of the server.
pub fn encrypted_at(address: &str) -> Storage {
    Storage::new(&Target::new(Provider::WebDav, &[("address", address)]), &vault()).unwrap()
}

fn vault() -> Secrets {
    let mut secrets = Secrets::default();
    secrets.0.insert("vault".to_owned(), "a public password".to_owned());
    secrets
}

fn storage_with(server: &TestServer, direct: bool, secrets: Secrets) -> Storage {
    storage_as(server, direct, secrets, "")
}

fn storage_as(server: &TestServer, direct: bool, secrets: Secrets, format: &str) -> Storage {
    let start = if direct { "remote.php/dav" } else { "" };
    if direct {
        for folder in ["/remote.php", "/remote.php/dav"] {
            if server.control.read(folder).is_none() && !server.control.all().contains_key(folder) {
                server.control.create_folder(folder);
            }
        }
    }
    let address = format!("{}/{start}", server.address().trim_end_matches('/'));
    Storage::new(&Target::new(Provider::WebDav, &[("address", &address), ("vault", format)]), &secrets).unwrap()
}

pub fn device(server: &TestServer) -> Device {
    device_with(server, false, quick())
}

pub fn device_with(server: &TestServer, direct: bool, options: Options) -> Device {
    device_on(server, storage(server, direct), options)
}

pub fn device_on(server: &TestServer, storage: Storage, options: Options) -> Device {
    let dir = tempfile::tempdir().unwrap();
    let files = Files::open(dir.path(), storage.clone(), options.clone()).unwrap();
    Device { files, control: server.control.clone(), dir, options, storage }
}

impl Device {
    /// As if the program had ended and was started again.
    pub async fn restart(self) -> Self {
        let storage = self.storage.clone();
        self.restart_with(storage).await
    }

    pub async fn restart_with(self, storage: Storage) -> Self {
        let Self { files, control, dir, options, .. } = self;
        drop(files);
        for _ in 0..200 {
            if let Ok(files) = Files::open(dir.path(), storage.clone(), options.clone()) {
                return Self { files, control, dir, options, storage };
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("the old one never ended");
    }

    pub async fn write(&self, path: &str, text: &str) -> Result<u64> {
        let (folder, name) = path.rsplit_once('/').unwrap();
        let folder = self.files.at(folder).await?.id;
        let handle = match self.files.find(folder, name).await {
            Ok(item) => {
                self.files.set_size(item.id, 0).await?;
                self.files.open_file(item.id, true)?
            }
            Err(_) => self.files.create_file(folder, name)?,
        };
        self.files.write(&handle, 0, text.as_bytes()).await?;
        Ok(handle.id())
    }

    pub async fn read(&self, path: &str) -> Result<String> {
        let item = self.files.at(path).await?;
        let handle = self.files.open_file(item.id, false)?;
        let size = self.files.about(item.id)?.size;
        Ok(String::from_utf8(self.files.read(&handle, 0..size).await?.to_vec()).unwrap())
    }

    pub async fn names(&self, folder: &str) -> Vec<String> {
        let id = self.files.at(folder).await.unwrap().id;
        names(self.files.list(id).await.unwrap())
    }

    pub async fn rename(&self, from: &str, to: &str) -> Result<()> {
        let (folder, name) = to.rsplit_once('/').unwrap();
        let (item, folder) = (self.files.at(from).await?.id, self.files.at(folder).await?.id);
        self.files.rename(item, folder, name, true)
    }

    pub async fn remove(&self, path: &str) -> Result<()> {
        self.files.remove(self.files.at(path).await?.id, true)
    }

    /// What the database says, for a test that fails.
    pub fn rows(&self) -> String {
        let db = rusqlite::Connection::open(self.dir.path().join("files.db")).unwrap();
        let mut query = db
            .prepare(
                "SELECT id, folder, parent, name, above, called, version, sent, mark, size, problem, leaves FROM item",
            )
            .unwrap();
        let rows = query.query_map([], |row| {
            let value = |at| row.get::<_, rusqlite::types::Value>(at).map(|value| format!("{value:?}"));
            (0..12).map(value).collect::<rusqlite::Result<Vec<_>>>().map(|values| values.join(" "))
        });
        let rows: Vec<String> =
            rows.unwrap().map(|row| row.unwrap().replace("Text", "").replace("Integer", "")).collect();
        format!("\nid folder parent name above called version sent mark size problem leaves\n{}", rows.join("\n"))
    }

    /// Everything is in a folder that exists, here and on the server.
    pub fn check(&self) {
        let db = rusqlite::Connection::open(self.dir.path().join("files.db")).unwrap();
        let query = "SELECT count(*) FROM item WHERE
            (above IS NOT NULL AND above NOT IN (SELECT id FROM item WHERE id = 1 OR above IS NOT NULL))
            OR (parent IS NOT NULL AND parent NOT IN (SELECT id FROM item))";
        let lost: u32 = db.query_row(query, [], |row| row.get(0)).unwrap();
        assert_eq!(lost, 0, "something points nowhere: {}", self.rows());
    }

    /// Everything that was done here is on the server. A slow computer may take long, as long as something moves.
    pub async fn finish(&self) {
        let start = Instant::now();
        let (mut moved, mut last) = (start, None);
        loop {
            self.files.wake();
            let finished = tokio::time::timeout(Duration::from_millis(500), self.files.finished()).await;
            self.check();
            if matches!(finished, Ok(Ok(()))) {
                return;
            }
            let status = self.files.status().unwrap();
            let now = Some((status.waiting_changes, status.saved.first().map(|past| past.time)));
            if now != last {
                (moved, last) = (Instant::now(), now);
            }
            assert!(
                moved.elapsed() < Duration::from_secs(20) && start.elapsed() < Duration::from_secs(120),
                "not finished: {:?}{}\nThe server has {:?}\nIts last changes: {:?}",
                self.files.status(),
                self.rows(),
                self.control.all().keys(),
                self.control.changed().iter().rev().take(12).collect::<Vec<_>>()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
}

pub fn names(items: Vec<Item>) -> Vec<String> {
    items.into_iter().map(|item| item.name).collect()
}

/// Everything on the server, as text. Folders end with `/`. Unfinished files that a broken connection left behind are
/// hidden from everybody and are removed some days later.
pub fn on_server(server: &TestServer) -> Vec<(String, String)> {
    let all = server.control.all().into_iter();
    let all =
        all.filter(|(path, _)| path != "/remote.php" && path != "/remote.php/dav" && !path.contains("/.mountli-"));
    all.map(|(path, content)| {
        let path = path.strip_prefix("/remote.php/dav").unwrap_or(&path).to_owned();
        match content {
            Some(content) => (path, String::from_utf8(content.to_vec()).unwrap()),
            None => (format!("{path}/"), String::new()),
        }
    })
    .collect()
}

/// The same through a storage, for a server that only has encrypted names.
pub async fn on_storage(storage: &Storage) -> Vec<(String, String)> {
    let (mut all, mut folders) = (Vec::new(), vec!["/".to_owned()]);
    while let Some(folder) = folders.pop() {
        for entry in storage.list(&folder).await.unwrap() {
            let path = format!("{folder}{}", entry.name);
            if entry.folder {
                folders.push(format!("{path}/"));
                all.push((format!("{path}/"), String::new()));
            } else {
                let text = storage.open(&path, entry.size, entry.mark).read(0..entry.size).await.unwrap();
                all.push((path, String::from_utf8(text.to_vec()).unwrap()));
            }
        }
    }
    all.sort();
    all
}

pub fn texts(pairs: &[(&str, &str)]) -> Vec<(String, String)> {
    pairs.iter().map(|(path, text)| ((*path).to_owned(), (*text).to_owned())).collect()
}
