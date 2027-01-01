//! Mountli and the official library of Cryptomator work on the same vaults, in turns. See `vault/run.sh`.
#![allow(clippy::unwrap_used)]

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    process::Command,
};

use mountli_storage::{Error, Expect, Progress, Provider, Secrets, Source, Storage, Target};
use mountli_testserver::TestServer;
use sha2::{Digest, Sha256};

const PASSWORD: &str = "a public password";

enum Step {
    Folder(String),
    /// With this size, and this number for its content. Replaces what is there.
    File(String, usize, u8),
    Move(String, String),
    Delete(String),
}

use Step::{Delete, File, Folder, Move};

/// The same bytes as in Check.java.
fn content(size: usize, seed: u8) -> Vec<u8> {
    (0..size).map(|at| (at * 31 + (at >> 8) + usize::from(seed)) as u8).collect()
}

/// What should be there, by path. A folder has no content.
#[derive(Default)]
struct Expected(BTreeMap<String, Option<Vec<u8>>>);

impl Expected {
    fn take(&mut self, steps: &[Step]) {
        // Cryptomator writes accents in the short way, whatever it is asked for.
        let usual = |path: &str| path.replace("u\u{308}", "ü");
        for step in steps {
            match step {
                Folder(path) => drop(self.0.insert(usual(path), None)),
                File(path, size, seed) => drop(self.0.insert(usual(path), Some(content(*size, *seed)))),
                Move(from, to) => {
                    for (path, content) in self.remove(&usual(from)) {
                        self.0.insert(format!("{}{path}", usual(to)), content);
                    }
                }
                Delete(path) => drop(self.remove(&usual(path))),
            }
        }
    }

    /// Everything at this path and in it, with the rest of its path.
    fn remove(&mut self, path: &str) -> Vec<(String, Option<Vec<u8>>)> {
        let inside = format!("{path}/");
        let found: Vec<_> = self.0.keys().filter(|key| *key == path || key.starts_with(&inside)).cloned().collect();
        found.into_iter().map(|key| (key[path.len()..].to_owned(), self.0.remove(&key).unwrap())).collect()
    }

    fn lines(&self) -> BTreeSet<String> {
        let file = |path: &String, content: &Vec<u8>| {
            let sum: String = Sha256::digest(content).iter().map(|byte| format!("{byte:02x}")).collect();
            format!("{path}\t{}\t{sum}", content.len())
        };
        let lines = self.0.iter().map(|(path, content)| match content {
            Some(content) => file(path, content),
            None => format!("{path}\tfolder"),
        });
        lines.chain(["/\tfolder".to_owned()]).collect()
    }
}

/// The official library takes these steps, and finds no damage after that. Returns everything that it sees.
fn library(vault: &Path, create: Option<&str>, steps: &[Step]) -> BTreeSet<String> {
    let work = tempfile::tempdir().unwrap();
    let (script, all) = (work.path().join("steps"), work.path().join("all"));
    let lines = create.map(|combo| format!("new\t{combo}\n")).into_iter().chain(steps.iter().map(|step| match step {
        Folder(path) => format!("folder\t{path}\n"),
        File(path, size, seed) => format!("file\t{path}\t{size}\t{seed}\n"),
        Move(from, to) => format!("move\t{from}\t{to}\n"),
        Delete(path) => format!("delete\t{path}\n"),
    }));
    fs::write(&script, lines.collect::<String>()).unwrap();
    let program = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/vault/Check.java");
    let library = std::env::var_os("MOUNTLI_CRYPTOFS").expect("MOUNTLI_CRYPTOFS, see vault/run.sh");
    let status = Command::new("java")
        .arg("--module-path")
        .arg(library)
        .args(["--add-modules", "org.cryptomator.cryptofs"])
        .arg(program)
        .arg(vault)
        .arg(PASSWORD)
        .args([&script, &all])
        .status()
        .unwrap();
    assert!(status.success(), "the library of Cryptomator is not happy with this vault");
    fs::read_to_string(all).unwrap().lines().map(str::to_owned).collect()
}

/// Mountli takes the same steps.
async fn mountli(storage: &Storage, steps: &[Step]) {
    for step in steps {
        match step {
            Folder(path) => storage.create_folder(path).await.unwrap(),
            File(path, size, seed) => {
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
            Move(from, to) => {
                let folder = storage.look(from, true).await.is_ok();
                storage.rename(from, to, folder).await.unwrap();
            }
            Delete(path) => match storage.look(path, false).await {
                Ok(entry) => storage.delete_file(path, entry.mark.as_ref()).await.unwrap(),
                Err(_) => storage.delete_folder(path).await.unwrap(),
            },
        }
    }
}

/// Everything that Mountli sees.
async fn seen(storage: &Storage) -> BTreeSet<String> {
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
            expected.0.insert(path, content);
        }
    }
    expected.lines()
}

/// From the server of this test to the disk, where the library is.
fn to_disk(server: &TestServer, vault: &Path) {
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

fn to_server(vault: &Path, server: &TestServer) {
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

fn open(server: &TestServer) -> Storage {
    let secrets = Secrets(BTreeMap::from([("vault".to_owned(), PASSWORD.to_owned())]));
    Storage::new(&Target::new(Provider::WebDav, &[("address", &server.address())]), &secrets).unwrap()
}

fn long(name: &str) -> String {
    format!("{name} {}", "und noch ein Stück ".repeat(10))
}

/// Everything that is special in this format: sizes around a piece, names around the limit, and accents.
fn first() -> Vec<Step> {
    let mut steps = vec![
        Folder("/Empty".to_owned()),
        Folder("/Folder".to_owned()),
        Folder("/Folder/Inside".to_owned()),
        Folder("/Folder/Inside/Deep".to_owned()),
        Folder(format!("/{}", long("Folder"))),
        File(format!("/{}/a.txt", long("Folder")), 40_000, 1),
        File("/Folder/Inside/Deep/a.txt".to_owned(), 5, 2),
        File(format!("/Folder/{}", long("File")), 70_000, 3),
        File("/Folder/Gr\u{fc}sse.txt".to_owned(), 10, 4),
        File("/Folder/Gru\u{308}sse 2.txt".to_owned(), 20, 5),
        File("/日本語 🏔️.txt".to_owned(), 30, 6),
        File("/.hidden & more, 100% #1?.txt".to_owned(), 40, 7),
    ];
    let sizes = [0, 1, 32_767, 32_768, 32_769, 65_535, 65_536, 65_537, 1_000_003];
    steps.extend(sizes.iter().map(|size| File(format!("/{size}.bin"), *size, 8)));
    // A name of 146 letters is the longest one that is not shortened.
    steps.extend((144..150).map(|length| File(format!("/{}", "n".repeat(length)), length, 9)));
    steps
}

fn second() -> Vec<Step> {
    vec![
        File("/32768.bin".to_owned(), 32_769, 20),
        File("/65537.bin".to_owned(), 0, 21),
        File(format!("/Folder/{}", long("File")), 32_768, 22),
        File("/Empty/new.txt".to_owned(), 100_000, 23),
        Folder("/Empty/New".to_owned()),
        Folder("/Gru\u{308}ne Ordner".to_owned()),
        File("/Gr\u{fc}ne Ordner/a.txt".to_owned(), 7, 24),
        Move("/Folder/Inside".to_owned(), "/Empty/Moved".to_owned()),
        Move(format!("/{}", long("Folder")), "/Short".to_owned()),
        Move("/Empty/New".to_owned(), format!("/{}", long("New"))),
        Move(format!("/Folder/{}", long("File")), "/Folder/short.bin".to_owned()),
        Move("/1.bin".to_owned(), format!("/Short/{}", long("One"))),
        Move(format!("/{}", "n".repeat(148)), format!("/{}", "n".repeat(151))),
        Delete("/0.bin".to_owned()),
        Delete(format!("/{}", "n".repeat(149))),
    ]
}

fn third() -> Vec<Step> {
    vec![
        Move("/Empty/Moved".to_owned(), "/Folder/Back".to_owned()),
        File("/Folder/Back/Deep/a.txt".to_owned(), 65_537, 40),
        File(format!("/{}/a.txt", long("New")), 3, 41),
        File("/32768.bin".to_owned(), 32_768, 42),
        Delete("/Short".to_owned()),
        Delete("/Empty".to_owned()),
    ]
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Java, see vault/run.sh"]
async fn a_vault_of_cryptomator_is_read_and_changed() {
    for combo in ["SIV_GCM", "SIV_CTRMAC"] {
        let work = tempfile::tempdir().unwrap();
        let vault = work.path().join("vault");
        fs::create_dir(&vault).unwrap();
        let (server, mut expected) = (TestServer::empty().unwrap(), Expected::default());

        expected.take(&first());
        assert_eq!(library(&vault, Some(combo), &first()), expected.lines(), "{combo}: the library itself");
        to_server(&vault, &server);
        let storage = open(&server);
        assert_eq!(seen(&storage).await, expected.lines(), "{combo}: Mountli reads");

        expected.take(&second());
        mountli(&storage, &second()).await;
        assert_eq!(seen(&storage).await, expected.lines(), "{combo}: Mountli changes");
        to_disk(&server, &vault);
        assert_eq!(library(&vault, None, &[]), expected.lines(), "{combo}: the library reads what Mountli changed");

        expected.take(&third());
        assert_eq!(library(&vault, None, &third()), expected.lines(), "{combo}: the library changes it again");
        to_server(&vault, &server);
        // One that still knows the old folders, and one that knows nothing.
        assert_eq!(seen(&storage).await, expected.lines(), "{combo}: Mountli reads again");
        assert_eq!(seen(&open(&server)).await, expected.lines(), "{combo}: another device reads");
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs Java, see vault/run.sh"]
async fn a_vault_of_mountli_is_read_and_changed_by_cryptomator() {
    let work = tempfile::tempdir().unwrap();
    let vault = work.path().join("vault");
    let (server, mut expected) = (TestServer::empty().unwrap(), Expected::default());
    let storage = open(&server);
    storage.create_vault().await.unwrap();
    to_disk(&server, &vault);
    assert_eq!(library(&vault, None, &[]), expected.lines(), "an empty one");

    for (number, steps) in [first(), second(), third()].iter().enumerate() {
        expected.take(steps);
        mountli(&storage, steps).await;
        assert_eq!(seen(&storage).await, expected.lines(), "{number}: Mountli");
        to_disk(&server, &vault);
        assert_eq!(library(&vault, None, &[]), expected.lines(), "{number}: the library reads");
    }
    let last = [Folder("/Last".to_owned()), File("/Last/a.txt".to_owned(), 50_000, 60), Delete("/Folder".to_owned())];
    expected.take(&last);
    assert_eq!(library(&vault, None, &last), expected.lines(), "the library changes");
    to_server(&vault, &server);
    assert_eq!(seen(&storage).await, expected.lines(), "Mountli reads again");
}

/// The same steps without the library, on every system and without Java.
#[tokio::test(flavor = "multi_thread")]
async fn two_devices_with_mountli_see_the_same() {
    let (server, mut expected) = (TestServer::empty().unwrap(), Expected::default());
    let (storage, other) = (open(&server), open(&server));
    storage.create_vault().await.unwrap();
    for (steps, by) in [(first(), &storage), (second(), &other), (third(), &storage)] {
        expected.take(&steps);
        mountli(by, &steps).await;
        assert_eq!(seen(&storage).await, expected.lines());
        assert_eq!(seen(&other).await, expected.lines());
    }
}
