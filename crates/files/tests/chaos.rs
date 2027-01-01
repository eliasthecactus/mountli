//! Two devices change the same files at random, and the server loses answers, breaks off, refuses and falls silent. In
//! the end all three have to show the same, and nothing may be lost that nobody has replaced or deleted.
#![allow(clippy::unwrap_used)]

mod common;

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use common::{Device, device_on, encrypted, encrypted_by_rclone, on_server, on_storage, storage};
use mountli_files::{Files, Options};
use mountli_storage::{AWAY, Storage};
use mountli_testserver::{Fault, TestServer};

/// The same numbers for the same seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 16) as usize % sides
    }

    fn pick<'a, T>(&mut self, from: &'a [T]) -> &'a T {
        &from[self.roll(from.len())]
    }
}

const FILES: [&str; 4] = ["a.txt", "b.txt", "c.txt", "d.txt"];
const FOLDERS: [&str; 3] = ["X", "Y", "Z"];

/// Everything that a device shows right now, without asking the server.
fn view(files: &Files) -> Vec<(String, u64, bool)> {
    let mut found = vec![("".to_owned(), Files::ROOT, true)];
    let mut at = 0;
    while at < found.len() {
        let (path, id, folder) = found[at].clone();
        if folder {
            for item in files.known(id).unwrap() {
                found.push((format!("{path}/{}", item.name), item.id, item.folder));
            }
        }
        at += 1;
    }
    found
}

async fn look_everywhere(files: &Files) {
    let mut folders = vec![Files::ROOT];
    while let Some(folder) = folders.pop() {
        if let Ok(items) = files.list(folder).await {
            folders.extend(items.iter().filter(|item| item.folder).map(|item| item.id));
        }
    }
}

struct World {
    server: TestServer,
    dice: Dice,
    count: usize,
    /// Every text that somebody saved.
    saved: BTreeSet<String>,
    /// Texts that somebody has seen and then replaced or deleted.
    over: BTreeSet<String>,
    log: Vec<String>,
    direct: bool,
    format: Format,
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Plain,
    Cryptomator,
    Rclone,
}

impl Format {
    fn open(self, server: &TestServer, direct: bool) -> Storage {
        match self {
            Self::Plain => storage(server, direct),
            Self::Cryptomator => encrypted(server, direct),
            Self::Rclone => encrypted_by_rclone(server, direct),
        }
    }
}

impl World {
    async fn there(&self) -> Vec<(String, String)> {
        // Somebody who knows nothing of what the devices remember.
        match self.format {
            Format::Plain => on_server(&self.server),
            format => on_storage(&format.open(&self.server, self.direct)).await,
        }
    }

    /// The text in a file, if the device can say it and has no other one by now. Reading takes time, and whoever
    /// deletes a file in this moment means what the device shows then.
    async fn text(&self, device: &Device, id: u64) -> Option<String> {
        let about = device.files.about(id).ok()?;
        let handle = device.files.open_file(id, false).ok()?;
        let bytes = device.files.read(&handle, 0..about.size).await.ok()?;
        let same = device.files.about(id).ok()?.edition == about.edition;
        same.then(|| String::from_utf8(bytes.to_vec()).unwrap())
    }

    /// The texts of all files in a folder, if the device knows all of them.
    async fn texts(&self, device: &Device, path: &str) -> Option<Vec<String>> {
        let mut texts = Vec::new();
        let start = format!("{path}/");
        // Whoever deletes a folder without ever looking into it means everything in it. Here somebody looks.
        let mut folders = vec![path.to_owned()];
        while let Some(path) = folders.pop() {
            if let Some((_, id, true)) = view(&device.files).into_iter().find(|(found, ..)| *found == path) {
                let inside = device.files.list(id).await.ok()?;
                folders.extend(inside.iter().filter(|item| item.folder).map(|item| format!("{path}/{}", item.name)));
            }
        }
        let inside = || {
            let all = view(&device.files).into_iter();
            let files = all.filter(|(found, _, folder)| !folder && (found == path || found.starts_with(&start)));
            files.map(|(_, id, _)| (id, device.files.about(id).unwrap().edition)).collect::<Vec<_>>()
        };
        let before = inside();
        for (id, _) in &before {
            texts.push(self.text(device, *id).await?);
        }
        (inside() == before).then_some(texts)
    }

    async fn act(&mut self, name: &str, device: &Device) {
        let all = view(&device.files);
        let folders: Vec<_> = all.iter().filter(|(path, _, folder)| *folder && path.len() < 6).cloned().collect();
        let (folder_path, folder, _) = self.dice.pick(&folders).clone();
        let some = self.dice.pick(&all).clone();
        let files = &device.files;
        match self.dice.roll(12) {
            0..=4 => {
                let file = *self.dice.pick(&FILES);
                let path = format!("{folder_path}/{file}");
                self.count += 1;
                // Lengths differ, because a server may only know size and time.
                let text = format!("{name}{}{}", self.count, ".".repeat(self.count));
                let known = files.known(folder).unwrap().into_iter().find(|item| item.name == file);
                let handle = match known {
                    Some(item) if item.folder => return,
                    Some(item) => {
                        let Some(old) = self.text(device, item.id).await else { return };
                        if files.set_size(item.id, 0).await.is_err() {
                            return;
                        }
                        self.log.push(format!("  instead of {}", old.trim_end_matches('.')));
                        self.over.insert(old);
                        files.open_file(item.id, true).unwrap()
                    }
                    None => match files.create_file(folder, file) {
                        Ok(handle) => handle,
                        Err(_) => return,
                    },
                };
                files.write(&handle, 0, text.as_bytes()).await.unwrap();
                self.log.push(format!("{name} writes {path}: {}", text.trim_end_matches('.')));
                self.saved.insert(text);
            }
            5 => {
                let new = *self.dice.pick(&FOLDERS);
                if files.create_folder(folder, new).is_ok() {
                    self.log.push(format!("{name} creates {folder_path}/{new}"));
                }
            }
            6 | 7 if some.1 != Files::ROOT => {
                let new = if some.2 { *self.dice.pick(&FOLDERS) } else { *self.dice.pick(&FILES) };
                let to = format!("{folder_path}/{new}");
                let Some(texts) = self.texts(device, &to).await else { return };
                if files.rename(some.1, folder, new, true).is_ok() {
                    if to != some.0 {
                        self.log.push(format!("  instead of {:?}", short_texts(&texts)));
                        self.over.extend(texts);
                    }
                    self.log.push(format!("{name} moves {} to {to}", some.0));
                }
            }
            8 if some.1 != Files::ROOT => {
                let Some(texts) = self.texts(device, &some.0).await else { return };
                if files.remove(some.1, true).is_ok() {
                    self.log.push(format!("{name} deletes {}: {:?}", some.0, short_texts(&texts)));
                    self.over.extend(texts);
                }
            }
            9 => {
                look_everywhere(files).await;
                self.log.push(format!("{name} looks"));
            }
            10 => {
                let fault = match self.dice.roll(4) {
                    0 => Fault::Refused(507),
                    1 => Fault::Refused(503),
                    // A server that takes files directly and keeps half of one cannot be helped.
                    2 if !self.direct => Fault::HalfAFile,
                    _ => Fault::LostAnswer,
                };
                self.server.control.fail([fault]);
                self.log.push(format!("the server prepares {fault:?}"));
            }
            _ => files.wake(),
        }
    }
}

async fn run(seed: u64, format: Format) {
    let direct = seed % 2 == 0;
    let server = TestServer::empty().unwrap();
    // Nobody looks at the server on its own account. This way the test knows what a person has seen.
    let options = Options { quiet: Duration::from_millis(5), fresh: Duration::from_secs(600), ..Options::default() };
    let (first, second) = (format.open(&server, direct), format.open(&server, direct));
    if format != Format::Plain {
        first.create_vault().await.unwrap();
    }
    let mut one = device_on(&server, first, options.clone());
    let two = device_on(&server, second, options);
    let dice = Dice(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let (count, saved, over, log) = (0, BTreeSet::new(), BTreeSet::new(), Vec::new());
    let mut world = World { server, dice, count, saved, over, log, direct, format };
    for _ in 0..90 {
        for (name, device) in [("one", &one), ("two", &two)] {
            world.act(name, device).await;
            device.check();
        }
        match world.dice.roll(8) {
            0..=2 => tokio::time::sleep(Duration::from_millis(world.dice.roll(25) as u64)).await,
            3 if world.dice.roll(4) == 0 => {
                one = one.restart().await;
                world.log.push("one starts again".to_owned());
            }
            _ => {}
        }
    }
    println!("{}", world.log.join("\n"));
    let problem = heal(&world, &one, &two).await;
    if let Some(problem) = problem {
        println!("Server: {:#?}", short(&world.there().await));
        println!("What happened there: {:#?}", world.server.control.history());
        println!("One: {:?}{}\nTwo: {:?}{}", one.files.status(), one.rows(), two.files.status(), two.rows());
        panic!("seed {seed}: {problem}");
    }
}

fn short_texts(texts: &[String]) -> Vec<&str> {
    texts.iter().map(|text| text.trim_end_matches('.')).collect()
}

fn short(all: &[(String, String)]) -> Vec<String> {
    all.iter().map(|(path, text)| format!("{path} {}", text.trim_end_matches('.'))).collect()
}

/// Waits until everything has arrived everywhere, and then compares.
async fn heal(world: &World, one: &Device, two: &Device) -> Option<String> {
    world.server.control.fail_no_more();
    for _ in 0..4 {
        for device in [one, two] {
            device.finish().await;
            device.files.wake();
            look_everywhere(&device.files).await;
        }
    }
    let there: BTreeMap<String, String> = world.there().await.into_iter().collect();
    for (name, device) in [("one", one), ("two", two)] {
        let mut here = BTreeMap::new();
        for (path, id, folder) in view(&device.files).into_iter().skip(1) {
            if folder {
                here.insert(format!("{path}/"), String::new());
            } else {
                let Some(text) = world.text(device, id).await else {
                    return Some(format!("{name} cannot read {path}"));
                };
                here.insert(path, text);
            }
        }
        if here != there {
            let here: Vec<_> = here.into_iter().collect();
            return Some(format!("{name} shows something else: {:#?}", short(&here)));
        }
    }
    let mut left: BTreeSet<&String> = there.values().collect();
    // After a lost answer, something may stay behind under a hidden name. An hour later, everybody sees it again.
    let hidden = world.server.control.all().into_iter().filter(|(path, _)| path.contains(AWAY));
    let hidden: Vec<_> = hidden.filter_map(|(_, content)| String::from_utf8(content?.to_vec()).ok()).collect();
    left.extend(&hidden);
    let lost: Vec<_> = world.saved.iter().filter(|text| !world.over.contains(*text) && !left.contains(text)).collect();
    (!lost.is_empty()).then(|| format!("lost: {lost:?}"))
}

#[test]
fn whatever_happens_nothing_gets_lost() {
    run_all(32, Format::Plain);
}

#[test]
fn nothing_gets_lost_in_an_encrypted_folder() {
    // Windows needs many seconds for each of them. Whoever changes `vault.rs` asks for more with `SEEDS=240`.
    run_all(8, Format::Cryptomator);
}

#[test]
fn nothing_gets_lost_in_a_folder_of_rclone() {
    run_all(8, Format::Rclone);
}

fn run_all(usual: u64, format: Format) {
    let number = |name: &str| std::env::var(name).ok().and_then(|text| text.parse::<u64>().ok());
    let seeds: Vec<u64> = match number("SEED") {
        Some(seed) => vec![seed],
        None => (1..=number("SEEDS").unwrap_or(usual)).collect(),
    };
    let workers: Vec<_> = (0..8)
        .map(|worker| {
            let mine: Vec<_> = seeds.iter().copied().skip(worker).step_by(8).collect();
            std::thread::spawn(move || {
                let mut failed = Vec::new();
                for seed in mine {
                    // One thread: between looking and changing, nothing else happens.
                    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
                    let work = std::panic::AssertUnwindSafe(|| runtime.block_on(run(seed, format)));
                    if std::panic::catch_unwind(work).is_err() {
                        failed.push(seed);
                    }
                }
                failed
            })
        })
        .collect();
    let failed: Vec<_> = workers.into_iter().flat_map(|worker| worker.join().unwrap()).collect();
    assert!(failed.is_empty(), "these seeds fail: {failed:?}");
}
