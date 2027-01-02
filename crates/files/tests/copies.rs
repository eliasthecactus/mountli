//! For systems that have copies of their own, such as Finder: whole files in and out, and news instead of questions.
#![allow(clippy::unwrap_used)]

mod common;

use std::{
    collections::BTreeMap,
    fs,
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use common::{Device, device_with, on_server, quick, texts};
use mountli_files::{Files, Item, Options, State};
use mountli_storage::{
    Error, Provider, Secrets, Storage, Target,
    oauth::{Access, Service},
};
use mountli_testserver::{
    Fault, TestServer,
    accounts::Accounts,
    content::{self, BIG, BIG_SIZE},
};
use tempfile::TempDir;

fn options() -> Options {
    Options { system_keeps: true, limit: 0, ..quick() }
}

struct Desk(TempDir);

impl Desk {
    fn new() -> Self {
        Self(tempfile::tempdir().unwrap())
    }

    fn file(&self, text: &str) -> PathBuf {
        let path = self.0.path().join("in");
        fs::write(&path, text).unwrap();
        path
    }

    async fn read(&self, files: &Files, item: &Item) -> String {
        let path = self.0.path().join("out");
        let _ = fs::remove_file(&path);
        files.copy_out(item.id, 0..item.size, &path, |_| {}).await.unwrap();
        fs::read_to_string(path).unwrap()
    }
}

fn time(seconds: u64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(1_700_000_000 + seconds)
}

#[tokio::test]
async fn whole_files_go_in_and_out() {
    let (server, desk) = (TestServer::empty().unwrap(), Desk::new());
    let device = device_with(&server, false, options());
    let files = &device.files;
    let plans = files.create_folder(Files::ROOT, "Plans").unwrap();
    let letter = files.add(Files::ROOT, "Letter.txt", &desk.file("one"), time(0)).await.unwrap();
    assert_eq!((letter.name.as_str(), letter.size, letter.state), ("Letter.txt", 3, State::Waiting));
    assert_eq!(desk.read(files, &letter).await, "one");
    device.finish().await;

    // The same once more is the same file, something else with this name is another one.
    let again = files.add(Files::ROOT, "Letter.txt", &desk.file("one"), time(1)).await.unwrap();
    assert_eq!(again.id, letter.id);
    // Two people can write something of the same length in the same moment.
    let twin = files.add(Files::ROOT, "Letter.txt", &desk.file("two"), time(1)).await.unwrap();
    assert!(twin.id != letter.id && desk.read(files, &twin).await == "two");
    files.remove(twin.id, false).unwrap();
    let other = files.add(Files::ROOT, "Letter.txt", &desk.file("other"), time(9)).await.unwrap();
    assert!(other.id != letter.id && other.name.starts_with("Letter (from this device, "), "{}", other.name);
    files.remove(other.id, false).unwrap();

    let second = files.take(letter.id, letter.edition, &desk.file("second"), time(20)).await.unwrap();
    assert!(second.edition > letter.edition);
    let moved = files.place(letter.id, plans.id, "Old letter.txt").unwrap();
    assert_eq!((moved.parent, moved.edition), (plans.id, second.edition));
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Plans/", ""), ("/Plans/Old letter.txt", "second")]));
    // That it has arrived is not new content.
    assert_eq!(files.about(letter.id).unwrap().edition, second.edition);

    // Nothing stays here once the server has it, and it can still be had.
    let start = Instant::now();
    while files.status().unwrap().here != 0 {
        assert!(start.elapsed() < Duration::from_secs(20), "the copy is still here{}", device.rows());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(desk.read(files, &files.about(letter.id).unwrap()).await, "second");
    files.remove(plans.id, true).unwrap();
    device.finish().await;
    assert_eq!(on_server(&server), []);
}

/// Tidying up happens every two seconds, and nothing can go while it is on its way.
#[tokio::test]
async fn a_copy_goes_although_its_upload_took_long() {
    let (server, desk) = (TestServer::empty().unwrap(), Desk::new());
    let device = device_with(&server, false, options());
    server.control.fail([Fault::Busy(Duration::from_secs(5))]);
    let letter = device.files.add(Files::ROOT, "Letter.txt", &desk.file("one"), time(0)).await.unwrap();
    assert_eq!(desk.read(&device.files, &letter).await, "one");
    device.finish().await;
    let start = Instant::now();
    while device.files.status().unwrap().here != 0 {
        assert!(start.elapsed() < Duration::from_secs(8), "the copy is still here{}", device.rows());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// SharePoint writes something into every document. Whoever saves twice in a row has not seen that, and is still alone.
#[tokio::test]
async fn what_sharepoint_adds_to_a_document_is_no_change_of_somebody_else() {
    let (accounts, desk, dir) = (Accounts::start().unwrap(), Desk::new(), tempfile::tempdir().unwrap());
    let mut service = Service::of(Provider::OneDrive).unwrap();
    (service.keys, service.files) = (format!("{}/keys", accounts.address()), Some(accounts.address()));
    let site = "https://contoso.sharepoint.com/sites/Team";
    let target = Target::new(Provider::OneDrive, &[("client", "mountli"), ("site", site)]);
    let login = Secrets([("refresh".to_owned(), accounts.sign_in())].into());
    let access = Access { service: Some(service), ..Access::default() };
    let files = Files::open(dir.path(), Storage::with(&target, &login, &access).unwrap(), options()).unwrap();
    let letter = files.at("/Letter.txt").await.unwrap();
    let start = Instant::now();
    let first = files.take_if(letter.id, letter.edition, &desk.file("PK, the first"), time(0), || true).await.unwrap();
    while files.about(letter.id).unwrap().edition == first.edition {
        assert!(start.elapsed() < Duration::from_secs(20), "nobody has noticed it");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    // The program still has what it has saved itself.
    files.take_if(letter.id, first.edition, &desk.file("PK, the second"), time(9), || true).await.unwrap();
    while files.status().unwrap().waiting_changes > 0 {
        assert!(start.elapsed() < Duration::from_secs(40), "{:?}", files.status());
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(accounts.letter().last().unwrap().starts_with("PK, the second"));
    assert!(files.status().unwrap().conflicts.is_empty());
    assert_eq!(files.list(Files::ROOT).await.unwrap().len(), 1);
}

#[tokio::test]
async fn a_change_of_an_old_version_does_not_replace_the_new_one() {
    let (server, desk) = (TestServer::empty().unwrap(), Desk::new());
    server.control.write("/Letter.txt", "one");
    let device = device_with(&server, false, options());
    let old = device.files.at("/Letter.txt").await.unwrap();
    server.control.write("/Letter.txt", "from elsewhere");
    tokio::time::sleep(Duration::from_millis(50)).await;
    let new = device.files.at("/Letter.txt").await.unwrap();
    assert!(new.id == old.id && new.edition > old.edition);

    // The system did not know about the new version yet.
    device.files.take(old.id, old.edition, &desk.file("mine"), time(0)).await.unwrap();
    device.finish().await;
    let all: BTreeMap<String, String> = on_server(&server).into_iter().collect();
    assert_eq!(all.len(), 2, "{all:?}");
    assert_eq!(all["/Letter.txt"], "from elsewhere");
    assert!(all.iter().any(|(name, text)| name.starts_with("/Letter (from this device, ") && text == "mine"));
    assert_eq!(device.files.status().unwrap().conflicts.len(), 1);
}

/// Mountli has a save and was ended before it could tell the system. Then somebody saves once more.
#[tokio::test]
async fn a_save_after_a_crash_is_not_a_conflict_with_the_one_before() {
    let (server, desk) = (TestServer::empty().unwrap(), Desk::new());
    server.control.write("/Letter.txt", "one");
    let device = device_with(&server, false, options());
    let files = &device.files;
    let letter = files.at("/Letter.txt").await.unwrap();
    for text in ["newer", "even newer", "newest"] {
        files.take_if(letter.id, letter.edition, &desk.file(text), time(0), || true).await.unwrap();
        device.finish().await;
    }
    assert_eq!(on_server(&server), texts(&[("/Letter.txt", "newest")]));
    assert!(files.status().unwrap().conflicts.is_empty());

    // What came in another way, such as from a browser, is not in the file of the system. That is a conflict.
    let now = files.about(letter.id).unwrap();
    files.take(now.id, now.edition, &desk.file("from a browser"), time(1)).await.unwrap();
    device.finish().await;
    files.take_if(now.id, now.edition, &desk.file("from the system"), time(2), || true).await.unwrap();
    device.finish().await;
    let all: BTreeMap<String, String> = on_server(&server).into_iter().collect();
    assert_eq!((all.len(), all["/Letter.txt"].as_str()), (2, "from a browser"), "{all:?}");
    assert!(all.values().any(|text| text == "from the system"));
    assert_eq!(files.status().unwrap().conflicts.len(), 1);
}

#[tokio::test]
async fn what_is_new_in_a_kept_folder_is_to_be_fetched() {
    let server = TestServer::empty().unwrap();
    for folder in ["/Kept", "/Other"] {
        server.control.create_folder(folder);
        server.control.write(&format!("{folder}/Old.txt"), "old");
    }
    let device = device_with(&server, false, options());
    let files = &device.files;
    let (kept, old) = (files.at("/Kept").await.unwrap(), files.at("/Kept/Old.txt").await.unwrap());
    files.at("/Other/Old.txt").await.unwrap();
    files.keep(kept.id, true).unwrap();
    assert!(files.stays(old.id).unwrap() && !files.stays(files.at("/Other").await.unwrap().id).unwrap());

    let since = files.latest().unwrap();
    assert_eq!(files.news_to_keep(since).unwrap(), (vec![], since));
    server.control.create_folder("/Kept/More");
    for path in ["/Kept/Old.txt", "/Kept/New.txt", "/Kept/More/Inside.txt", "/Other/New.txt"] {
        server.control.write(path, "from elsewhere");
    }
    tokio::time::sleep(Duration::from_millis(50)).await;
    files.list(files.at("/Other").await.unwrap().id).await.unwrap();
    let new = files.list(kept.id).await.unwrap();
    let (mut wanted, until) = files.news_to_keep(since).unwrap();
    wanted.sort_unstable();
    let mut all: Vec<_> = new.iter().map(|item| item.id).collect();
    all.sort_unstable();
    assert_eq!((wanted, all.len()), (all.clone(), 3));

    // Once somebody has looked into the new folder, only what is in it is new.
    let inside = files.at("/Kept/More/Inside.txt").await.unwrap();
    assert_eq!(files.news_to_keep(until).unwrap().0, vec![inside.id]);
}

#[tokio::test]
async fn a_part_of_a_file_comes_without_the_rest() {
    let (server, desk) = (TestServer::local().unwrap(), Desk::new());
    let device = device_with(&server, false, options());
    let film = device.files.at(BIG).await.unwrap();
    let (start, path) = (BIG_SIZE / 2 + 5, desk.0.path().join("part"));
    device.files.copy_out(film.id, start..start + 1_000, &path, |_| {}).await.unwrap();
    let mut expected = vec![0; 1_000];
    content::fill(BIG, start, &mut expected);
    assert_eq!(fs::read(&path).unwrap()[start as usize..], expected);
    assert_eq!(server.control.asked(BIG), std::slice::from_ref(&(start..start + 1_000)));
    assert_eq!(device.files.status().unwrap().here, 0);
}

#[tokio::test]
async fn a_file_that_somebody_writes_into_is_not_taken() {
    let (server, desk) = (TestServer::empty().unwrap(), Desk::new());
    let device = device_with(&server, false, options());
    let (files, path) = (&device.files, desk.file("half"));
    let answer = files.add_if(Files::ROOT, "Letter.txt", &path, time(0), || false).await;
    assert!(matches!(answer, Err(Error::Changed)), "{answer:?}");
    assert!(files.known(Files::ROOT).unwrap().is_empty());

    // A file that may not be changed is no problem.
    let mut permissions = fs::metadata(&path).unwrap().permissions();
    permissions.set_readonly(true);
    fs::set_permissions(&path, permissions).unwrap();
    let letter = files.add_if(Files::ROOT, "Letter.txt", &path, time(0), || true).await.unwrap();
    let whole = desk.0.path().join("whole");
    fs::write(&whole, "whole").unwrap();
    let answer = files.take_if(letter.id, letter.edition, &whole, time(5), || false).await;
    assert!(matches!(answer, Err(Error::Changed)), "{answer:?}");
    assert_eq!(files.about(letter.id).unwrap().edition, letter.edition);
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Letter.txt", "half")]));
}

#[tokio::test]
async fn a_file_is_taken_completely_or_not_at_all() {
    let (server, desk) = (TestServer::empty().unwrap(), Desk::new());
    server.control.write("/Letter.txt", "one");
    let device = device_with(&server, false, options());
    let files = &device.files;
    let letter = files.at("/Letter.txt").await.unwrap();
    // As if Mountli was ended just before its last step.
    let database = rusqlite::Connection::open(files.dir().join("files.db")).unwrap();
    database
        .execute_batch("CREATE TRIGGER crash BEFORE UPDATE OF safe ON item BEGIN SELECT RAISE(ABORT, 'crash'); END")
        .unwrap();
    assert!(files.take(letter.id, letter.edition, &desk.file("two"), time(5)).await.is_err());
    assert_eq!(files.about(letter.id).unwrap(), letter);
    database.execute_batch("DROP TRIGGER crash").unwrap();
    files.take(letter.id, letter.edition, &desk.file("two"), time(5)).await.unwrap();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Letter.txt", "two")]));
}

#[tokio::test]
async fn a_part_is_handed_out_if_it_is_the_right_version() {
    let (server, desk) = (TestServer::empty().unwrap(), Desk::new());
    server.control.write("/Letter.txt", "one two");
    let device = device_with(&server, false, options());
    let files = &device.files;
    let letter = files.at("/Letter.txt").await.unwrap();
    let read = async |edition| {
        let mut text = Vec::new();
        let answer = files.hand_out(letter.id, edition, 4..7, |piece| {
            text.extend_from_slice(piece);
            Ok(())
        });
        answer.await.map(|()| String::from_utf8(text).unwrap())
    };
    assert_eq!(read(letter.edition).await.unwrap(), "two");
    let new = files.take(letter.id, letter.edition, &desk.file("and three"), time(0)).await.unwrap();
    assert!(matches!(read(letter.edition).await, Err(Error::Changed)));
    assert_eq!(read(new.edition).await.unwrap(), "thr");
}

#[tokio::test]
async fn a_newer_version_is_noticed_while_reading() {
    let (server, desk) = (TestServer::empty().unwrap(), Desk::new());
    server.control.write("/Letter.txt", "one");
    let device = device_with(&server, false, Options { fresh: Duration::from_secs(60), ..options() });
    let old = device.files.at("/Letter.txt").await.unwrap();
    server.control.write("/Letter.txt", "newer");
    let path = desk.0.path().join("out");
    let answer = device.files.copy_out(old.id, 0..3, &path, |_| {}).await;
    assert!(matches!(answer, Err(Error::Changed)), "{answer:?}");
    assert_eq!(desk.read(&device.files, &device.files.about(old.id).unwrap()).await, "newer");
}

/// What a system knows that only ever reads the news.
#[derive(Default)]
struct Mirror {
    until: u64,
    items: BTreeMap<u64, Item>,
}

impl Mirror {
    fn read(&mut self, files: &Files) {
        loop {
            let news = files.news(self.until).unwrap().unwrap();
            self.until = news.until;
            // Everything in a folder goes together with it.
            let mut gone = news.gone;
            while let Some(id) = gone.pop() {
                self.items.remove(&id);
                gone.extend(self.items.values().filter(|item| item.parent == id).map(|item| item.id));
            }
            self.items.extend(news.changed.into_iter().map(|item| (item.id, item)));
            if !news.more {
                return;
            }
        }
    }

    async fn check(&mut self, device: &Device) {
        self.read(&device.files);
        let mut all = BTreeMap::new();
        let mut folders = vec![Files::ROOT];
        while let Some(folder) = folders.pop() {
            for item in device.files.known(folder).unwrap() {
                if item.folder {
                    folders.push(item.id);
                }
                all.insert(item.id, item);
            }
        }
        // Whether content is here as well is nothing that such a system wants to know.
        let waits = |state| matches!(state, State::Waiting | State::Sending);
        let plain = |(id, item): (&u64, &Item)| (*id, Item { state: State::Both, ..item.clone() }, waits(item.state));
        let (known, all): (Vec<_>, Vec<_>) = (self.items.iter().map(plain).collect(), all.iter().map(plain).collect());
        let wrong = known.iter().zip(&all).find(|(known, real)| known != real);
        assert!(wrong.is_none() && known.len() == all.len(), "{wrong:?}");
    }
}

#[tokio::test]
async fn whoever_reads_the_news_knows_everything() {
    let (server, desk) = (TestServer::empty().unwrap(), Desk::new());
    for number in 0..700 {
        server.control.write(&format!("/File {number}.txt"), "one");
    }
    server.control.create_folder("/Plans");
    server.control.write("/Plans/A.txt", "a");
    let device = device_with(&server, false, options());
    let mut mirror = Mirror { until: device.files.latest().unwrap(), ..Mirror::default() };
    device.names("/Plans").await;
    mirror.check(&device).await;
    assert_eq!(mirror.items.len(), 702);

    let first = device.files.at("/File 1.txt").await.unwrap();
    device.files.take(first.id, first.edition, &desk.file("second"), time(0)).await.unwrap();
    device.files.keep(first.id, true).unwrap();
    device.rename("/Plans", "/Old plans").await.unwrap();
    device.remove("/File 2.txt").await.unwrap();
    mirror.check(&device).await;
    server.control.remove("/File 3.txt");
    server.control.write("/File 4.txt", "changed");
    server.control.write("/New.txt", "new");
    device.finish().await;
    device.names("/").await;
    mirror.check(&device).await;
    assert!(mirror.items[&first.id].kept && mirror.items[&first.id].state == State::Both);

    // The numbers go on after a restart, and nobody can ask about the future.
    let until = mirror.until;
    let device = device.restart().await;
    assert_eq!(device.files.latest().unwrap(), until);
    device.remove("/Old plans").await.unwrap();
    mirror.check(&device).await;
    assert_eq!(device.files.news(u64::from(u32::MAX)).unwrap(), None);
}
