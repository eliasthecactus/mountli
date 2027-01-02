//! Finder with the real extension. macOS only accepts this from inside the signed app, so `scripts/apple.sh test` puts
//! this program there and starts it.
#![cfg(target_os = "macos")]
#![allow(clippy::unwrap_used)]

use std::{
    fs::{self, File},
    io::{Read, Write},
    os::unix::fs::{FileExt, MetadataExt},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use mountli_engine::{Engine, Location};
use mountli_files::{Files, Item};
use mountli_testserver::{
    TestServer,
    content::{self, BIG, BIG_SIZE, MANY, MANY_COUNT, ODD},
};
use serde_json::json;

/// One location, its folder in Finder, and its server.
struct Mac {
    engine: Option<Engine>,
    id: String,
    folder: PathBuf,
    server: TestServer,
    data: PathBuf,
}

fn soon(what: &str, seconds: u64, fits: impl Fn() -> bool) {
    let start = Instant::now();
    while !fits() {
        assert!(start.elapsed() < Duration::from_secs(seconds), "after {seconds} s still not: {what}");
        thread::sleep(Duration::from_millis(50));
    }
    println!("    {what}: {:.1} s", start.elapsed().as_secs_f64());
}

fn open(data: &Path) -> Engine {
    let engine = mountli_system::open(data).unwrap();
    engine.start().unwrap();
    engine
}

/// Only what says which locations there are. Everything else starts from the beginning.
fn copy(from: &Path, to: &Path) {
    for file in fs::read_dir(from).unwrap().flatten().filter(|entry| entry.path().is_file()) {
        fs::copy(file.path(), to.join(file.file_name())).unwrap();
    }
}

fn blocks(path: &Path) -> u64 {
    fs::metadata(path).unwrap().blocks()
}

impl Mac {
    /// macOS asks a person for every new folder whether this program may look into it. It remembers the answer by the
    /// number of the location, so all tests use the same one, also the next time.
    fn new(name: &str, server: TestServer) -> Self {
        let place = std::env::temp_dir().join("mountli-finder-test");
        let (data, first) = (place.join("data"), place.join("first"));
        let form = json!({ "name": name, "provider": "webdav", "options": { "address": server.address() } });
        let _ = fs::remove_dir_all(&data);
        fs::create_dir_all(&data).unwrap();
        if first.exists() {
            copy(&first, &data);
        } else {
            let engine = open(&data);
            engine.call("location.add", json!({ "form": form })).unwrap();
            // So that the next one only appears in Finder when it has its server.
            let id = engine.overview().unwrap().locations.remove(0).id;
            engine.call("location.pause", json!({ "id": id, "paused": true })).unwrap();
            engine.end();
            drop(engine);
            fs::create_dir(&first).unwrap();
            copy(&data, &first);
        }
        let engine = open(&data);
        let id = engine.overview().unwrap().locations.remove(0).id;
        engine.call("location.change", json!({ "id": id, "form": form })).unwrap();
        engine.call("location.pause", json!({ "id": id, "paused": false })).unwrap();
        let mut mac = Self { engine: Some(engine), id, folder: PathBuf::new(), server, data };
        // Without the switch in System Settings, macOS lets everybody who opens the folder wait forever.
        thread::sleep(Duration::from_secs(2));
        assert_eq!(mac.location().problem, None);
        mac.find();
        mac
    }

    fn location(&self) -> Location {
        self.engine.as_ref().unwrap().overview().unwrap().locations.remove(0)
    }

    fn files(&self) -> Files {
        self.engine.as_ref().unwrap().files(&self.id).unwrap()
    }

    /// What Mountli knows about a file in the top folder.
    fn known(&self, path: &str) -> Item {
        let all = self.files().known(Files::ROOT).unwrap();
        all.into_iter().find(|item| item.name == path.trim_start_matches('/')).unwrap()
    }

    fn find(&mut self) {
        soon("the folder has a place", 25, || self.location().folder.is_some());
        self.folder = PathBuf::from(self.location().folder.unwrap());
        soon("the folder can be read", 20, || fs::read_dir(&self.folder).is_ok());
    }

    fn at(&self, path: &str) -> PathBuf {
        self.folder.join(path.trim_start_matches('/'))
    }

    fn there(&self, path: &str, text: &str) -> bool {
        self.server.control.read(path).is_some_and(|content| content == text)
    }

    /// As if the app had ended.
    fn stop(&mut self) {
        let engine = self.engine.take().unwrap();
        engine.end();
        drop(engine);
    }

    fn start(&mut self) {
        self.engine = Some(open(&self.data));
        self.find();
    }
}

impl Drop for Mac {
    fn drop(&mut self) {
        if let Some(engine) = &self.engine {
            // macOS hears a moment after the server that a file has arrived. Until then, it would put it aside.
            thread::sleep(Duration::from_secs(2));
            let _ = engine.call("location.remove", json!({ "id": self.id, "force": true }));
        }
    }
}

#[test]
#[ignore = "only inside the signed app, see scripts/apple.sh"]
fn what_programs_do_arrives_on_the_server() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "one");
    server.control.create_folder("/Plans");
    server.control.write("/Plans/Old.txt", "old");
    let mac = Mac::new("Mountli test one", server);
    assert_eq!(fs::read_to_string(mac.at("Letter.txt")).unwrap(), "one");

    fs::write(mac.at("New.txt"), "new").unwrap();
    soon("a new file is on the server", 20, || mac.there("/New.txt", "new"));
    fs::write(mac.at("Letter.txt"), "second").unwrap();
    soon("a change is on the server", 20, || mac.there("/Letter.txt", "second"));

    // As most programs save: write next to it, then take its place.
    fs::write(mac.at("Letter.tmp"), "third").unwrap();
    fs::rename(mac.at("Letter.tmp"), mac.at("Letter.txt")).unwrap();
    soon("a file takes the place of another", 20, || {
        mac.there("/Letter.txt", "third") && mac.server.control.read("/Letter.tmp").is_none()
    });

    fs::create_dir_all(mac.at("Work/2027")).unwrap();
    fs::rename(mac.at("New.txt"), mac.at("Work/2027/Moved.txt")).unwrap();
    soon("a file moves", 20, || mac.there("/Work/2027/Moved.txt", "new"));
    fs::rename(mac.at("Plans"), mac.at("Work/Plans")).unwrap();
    soon("a folder moves", 20, || mac.there("/Work/Plans/Old.txt", "old"));
    fs::remove_file(mac.at("Letter.txt")).unwrap();
    soon("a file is deleted", 20, || mac.server.control.read("/Letter.txt").is_none());
    fs::remove_dir_all(mac.at("Work")).unwrap();
    soon("nothing is left", 30, || mac.server.control.all().is_empty());
    let status = mac.files().status().unwrap();
    assert!(status.conflicts.is_empty() && status.problems.is_empty(), "{status:?}");
}

#[test]
#[ignore = "only inside the signed app, see scripts/apple.sh"]
fn what_others_do_appears_and_nobody_loses_anything() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "one");
    server.control.write("/Gone.txt", "gone");
    let mac = Mac::new("Mountli test two", server);
    assert_eq!(fs::read_to_string(mac.at("Letter.txt")).unwrap(), "one");
    mac.server.control.write("/Letter.txt", "from elsewhere");
    mac.server.control.write("/New.txt", "new");
    mac.server.control.remove("/Gone.txt");
    soon("the changes of others appear", 45, || {
        mac.at("New.txt").exists()
            && !mac.at("Gone.txt").exists()
            && fs::read_to_string(mac.at("Letter.txt")).is_ok_and(|text| text == "from elsewhere")
    });

    // Both change the same file at the same time.
    mac.server.control.write("/Letter.txt", "theirs, and longer");
    fs::write(mac.at("Letter.txt"), "mine").unwrap();
    soon("both versions are on the server", 30, || {
        let all = mac.server.control.all();
        let has = |text: &str| all.values().flatten().any(|content| content == text);
        has("theirs, and longer") && has("mine")
    });
    soon("both versions are in Finder", 45, || {
        let all = fs::read_dir(&mac.folder).unwrap().flatten();
        let texts: Vec<_> = all.filter_map(|entry| fs::read_to_string(entry.path()).ok()).collect();
        texts.iter().any(|text| text == "mine") && texts.iter().any(|text| text == "theirs, and longer")
    });
    assert_eq!(mac.files().status().unwrap().conflicts.len(), 1);
}

#[test]
#[ignore = "only inside the signed app, see scripts/apple.sh"]
fn a_change_without_the_app_or_the_server_is_sent_later() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "one");
    let mut mac = Mac::new("Mountli test three", server);
    assert_eq!(fs::read_to_string(mac.at("Letter.txt")).unwrap(), "one");
    mac.server.control.fall_silent();
    fs::write(mac.at("Letter.txt"), "without the server").unwrap();
    thread::sleep(Duration::from_secs(3));
    assert_eq!(fs::read_to_string(mac.at("Letter.txt")).unwrap(), "without the server");
    mac.server.control.come_back();
    soon("the server has it", 40, || mac.there("/Letter.txt", "without the server"));

    mac.stop();
    assert_eq!(fs::read_to_string(mac.at("Letter.txt")).unwrap(), "without the server");
    fs::write(mac.at("Letter.txt"), "without the app").unwrap();
    fs::write(mac.at("New.txt"), "new").unwrap();
    thread::sleep(Duration::from_secs(2));
    assert!(!mac.there("/Letter.txt", "without the app"));
    mac.start();
    soon("the server has both", 40, || mac.there("/Letter.txt", "without the app") && mac.there("/New.txt", "new"));
}

#[test]
#[ignore = "only inside the signed app, see scripts/apple.sh"]
fn big_files_come_in_parts_and_can_stay() {
    let mac = Mac::new("Mountli test four", TestServer::local().unwrap());
    let start = Instant::now();
    assert_eq!(fs::read_dir(mac.at(MANY)).unwrap().count(), MANY_COUNT);
    println!("    {MANY_COUNT} files: {} ms", start.elapsed().as_millis());

    let (film, mut piece, mut expected) = (mac.at(BIG), vec![0; 1 << 20], vec![0; 1 << 20]);
    let start = Instant::now();
    File::open(&film).unwrap().read_exact_at(&mut piece, BIG_SIZE / 2).unwrap();
    content::fill(BIG, BIG_SIZE / 2, &mut expected);
    assert!(piece == expected, "the middle is wrong");
    let asked: u64 = mac.server.control.asked(BIG).iter().map(|part| part.end - part.start).sum();
    println!("    the middle: {} ms, {} MB", start.elapsed().as_millis(), asked >> 20);
    assert!(asked < 64 << 20, "{asked}");

    let (start, mut file, mut at) = (Instant::now(), File::open(&film).unwrap(), 0);
    loop {
        let count = file.read(&mut piece);
        let count = count.unwrap_or_else(|error| panic!("at {at}: {error} (macOS says this also about a full disk)"));
        if count == 0 {
            break;
        }
        content::fill(BIG, at, &mut expected[..count]);
        assert!(piece[..count] == expected[..count], "wrong at {at}");
        at += count as u64;
    }
    assert_eq!(at, BIG_SIZE);
    println!("    1 GB: {:.1} s, {} requests", start.elapsed().as_secs_f64(), mac.server.control.asked(BIG).len());
    drop(file);

    // The space can be freed, and a file that is kept works without the server.
    mac.files().free(mac.known(BIG).id).unwrap();
    soon("the space is free", 30, || blocks(&film) == 0);
    assert_eq!(blocks(&mac.at(ODD)), 0);
    mac.files().keep(mac.known(ODD).id, true).unwrap();
    soon("a kept file is here", 30, || blocks(&mac.at(ODD)) > 0);
    mac.files().keep(mac.known("Notes").id, true).unwrap();
    soon("so is what is in a kept folder", 30, || blocks(&mac.at("Notes/Deep.txt")) > 0);
    // What others do there later comes as well, without anybody looking at it.
    mac.server.control.write("/Notes/New.txt", vec![1; 50_000]);
    mac.server.control.write("/Notes/Deep.txt", vec![2; 150_000]);
    mac.server.control.create_folder("/Notes/More");
    mac.server.control.write("/Notes/More/Inside.txt", vec![3; 50_000]);
    let here = |path: &str, size: u64| mac.at(path).metadata().is_ok_and(|now| now.len() == size && now.blocks() > 0);
    soon("so is a new file in it", 60, || here("Notes/New.txt", 50_000));
    soon("and a new version", 60, || here("Notes/Deep.txt", 150_000));
    soon("and a new folder with a file", 60, || here("Notes/More/Inside.txt", 50_000));
    mac.server.control.fall_silent();
    assert!(!fs::read(mac.at(ODD)).unwrap().is_empty());
    assert!(fs::read(mac.at("Notes/Deep.txt")).unwrap() == vec![2; 150_000]);
    assert!(fs::read(mac.at("Notes/More/Inside.txt")).unwrap() == vec![3; 50_000]);
    let start = Instant::now();
    let answer = File::open(&film).and_then(|file| file.read_exact_at(&mut piece, 0));
    println!("    without the server: {answer:?} after {:.1} s", start.elapsed().as_secs_f64());
    assert!(answer.is_err() && start.elapsed() < Duration::from_secs(60));
    mac.server.control.come_back();
}

#[test]
#[ignore = "only inside the signed app, see scripts/apple.sh"]
fn what_came_while_the_app_was_closed_is_fetched() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Notes");
    server.control.write("/Notes/Old.txt", vec![1; 50_000]);
    let mut mac = Mac::new("Mountli test six", server);
    mac.files().keep(mac.known("Notes").id, true).unwrap();
    soon("a kept folder is here", 30, || blocks(&mac.at("Notes/Old.txt")) > 0);
    mac.stop();
    mac.server.control.write("/Notes/Old.txt", vec![2; 150_000]);
    mac.server.control.write("/Notes/New.txt", vec![3; 50_000]);
    mac.server.control.create_folder("/Notes/More");
    mac.server.control.write("/Notes/More/Inside.txt", vec![4; 50_000]);
    mac.start();
    // Nobody looks into the folder, and nobody opens a file. The next regular look would find it too, but only later.
    let here = |path: &str, size: u64| mac.at(path).metadata().is_ok_and(|now| now.len() == size && now.blocks() > 0);
    soon("the new version is here", 10, || here("Notes/Old.txt", 150_000));
    soon("so is a new file", 10, || here("Notes/New.txt", 50_000));
    soon("and a new folder with a file", 10, || here("Notes/More/Inside.txt", 50_000));
    mac.server.control.fall_silent();
    assert!(fs::read(mac.at("Notes/Old.txt")).unwrap() == vec![2; 150_000]);
    mac.server.control.come_back();
}

#[test]
#[ignore = "only inside the signed app, see scripts/apple.sh"]
fn excluded_names_stay_and_everything_else_comes() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    server.control.write("/Work/Plan.txt", vec![1; 50_000]);
    server.control.write("/old.iso", "one");
    let mut mac = Mac::new("Mountli test seven", server);
    let change = |mac: &mut Mac, never: &[&str], everything: bool| {
        let form = json!({ "name": "Mountli test seven", "provider": "webdav", "never": never, "everything": everything,
            "options": { "address": mac.server.address() } });
        mac.engine.as_ref().unwrap().call("location.change", json!({ "id": mac.id, "form": form })).unwrap();
        mac.find();
    };
    change(&mut mac, &["node_modules", "*.iso"], true);
    // Nobody looks into the folder.
    soon("everything comes by itself", 30, || blocks(&mac.at("Work/Plan.txt")) > 0);

    fs::create_dir(mac.at("node_modules")).unwrap();
    fs::write(mac.at("node_modules/a.js"), "a").unwrap();
    fs::write(mac.at("Linux.iso"), "new").unwrap();
    fs::write(mac.at("old.iso"), "two").unwrap();
    fs::write(mac.at("Letter.txt"), "letter").unwrap();
    soon("what the server has already goes on as before", 30, || mac.there("/old.iso", "two"));
    soon("so does everything else", 30, || mac.there("/Letter.txt", "letter"));
    thread::sleep(Duration::from_secs(3));
    let all = || mac.server.control.all().into_keys().collect::<Vec<_>>();
    assert_eq!(all(), ["/Letter.txt", "/Work", "/Work/Plan.txt", "/old.iso"]);
    assert_eq!(fs::read_to_string(mac.at("node_modules/a.js")).unwrap(), "a");
    assert_eq!(mac.location().waiting.changes, 0);

    // Without the pattern, macOS asks again for what it has kept to itself.
    change(&mut mac, &[], false);
    soon("a folder goes on its way", 40, || mac.there("/node_modules/a.js", "a"));
    soon("and so does a file", 40, || mac.there("/Linux.iso", "new"));
}

#[test]
#[ignore = "only inside the signed app, see scripts/apple.sh"]
fn a_big_file_goes_to_the_server() {
    let mac = Mac::new("Mountli test five", TestServer::empty().unwrap());
    let (start, mut piece) = (Instant::now(), vec![0; 1 << 20]);
    let mut file = File::create(mac.at("Film.mov")).unwrap();
    for number in 0..256_u64 {
        content::fill(BIG, number << 20, &mut piece);
        file.write_all(&piece).unwrap();
    }
    drop(file);
    println!("    256 MB written: {} ms", start.elapsed().as_millis());
    soon("256 MB are on the server", 60, || mac.server.control.all().contains_key("/Film.mov"));
    let content = mac.server.control.read("/Film.mov").unwrap();
    assert!(content.len() == 256 << 20 && content.ends_with(&piece));
}
