//! The extension asks, the app answers, over a real socket.
#![cfg(unix)]
#![allow(clippy::unwrap_used)]

use std::{
    fs,
    path::PathBuf,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use mountli_apple::{Ask, Call, Desk, Item, News, Refusal, Reply, serve};
use mountli_files::{Files, Never, Options};
use mountli_storage::{Provider, Secrets, Storage, Target};
use mountli_testserver::{
    TestServer,
    content::{self, BIG, BIG_SIZE},
};
use tempfile::TempDir;
use tokio::{net::UnixListener, runtime::Runtime};

struct App {
    runtime: Runtime,
    files: Files,
    desk: Desk,
    dir: TempDir,
}

impl App {
    fn new(server: &TestServer) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        // A socket needs a short path.
        let dir = tempfile::Builder::new().tempdir_in("/tmp").unwrap();
        let _inside = runtime.enter();
        let target = Target::new(Provider::WebDav, &[("address", &server.address())]);
        let storage = Storage::new(&target, &Secrets::default()).unwrap();
        let options = Options {
            limit: 0,
            system_keeps: true,
            quiet: Duration::from_millis(40),
            fresh: Duration::ZERO,
            never: Never::new(["node_modules", "*.iso"]),
            ..Options::default()
        };
        let files = Files::open(&dir.path().join("files"), storage, options).unwrap();
        let socket = dir.path().join("socket");
        let (listener, known) = (UnixListener::bind(&socket).unwrap(), files.clone());
        runtime.spawn(serve(listener, move |location| (location == "7").then(|| known.clone())));
        drop(_inside);
        Self { runtime, files, desk: Desk { socket, location: "7".to_owned() }, dir }
    }

    fn ask(&self, ask: Ask) -> Result<Reply, Refusal> {
        self.desk.ask(ask, &Call::default(), |_| {})
    }

    fn item(&self, ask: Ask) -> Item {
        match self.ask(ask).unwrap() {
            Reply::Item(item) => item,
            other => panic!("{other:?}"),
        }
    }

    fn list(&self, folder: u64) -> Vec<Item> {
        match self.ask(Ask::List { folder }).unwrap() {
            Reply::Items(items) => items,
            other => panic!("{other:?}"),
        }
    }

    fn news(&self, since: u64) -> Option<News> {
        match self.ask(Ask::News { since }).unwrap() {
            Reply::News(news) => news,
            other => panic!("{other:?}"),
        }
    }

    fn file(&self, text: &str) -> PathBuf {
        let path = self.dir.path().join("in");
        fs::write(&path, text).unwrap();
        path
    }

    fn finish(&self) {
        self.files.wake();
        let _inside = self.runtime.enter();
        let wait = tokio::time::timeout(Duration::from_secs(20), self.files.finished());
        self.runtime.block_on(wait).unwrap().unwrap();
    }
}

fn code(answer: Result<Reply, Refusal>) -> String {
    answer.unwrap_err().code().to_owned()
}

#[test]
fn files_are_created_changed_moved_and_deleted() {
    let server = TestServer::empty().unwrap();
    let app = App::new(&server);
    let root = app.item(Ask::About { id: Files::ROOT });
    assert!(root.folder && root.writable);
    let Reply::Number(start) = app.ask(Ask::Latest).unwrap() else { panic!() };

    let plans = app.item(Ask::CreateFolder { folder: root.id, name: "Plans".to_owned() });
    let again = app.item(Ask::CreateFolder { folder: root.id, name: "Plans".to_owned() });
    assert_eq!(again.id, plans.id);
    let create = |name: &str, text| Ask::Create {
        folder: root.id,
        name: name.to_owned(),
        from: app.file(text),
        modified: 1_700_000_000_123,
    };
    let letter = app.item(create("Letter.txt", "one"));
    assert!((letter.size, letter.modified, letter.uploaded) == (3, 1_700_000_000_123, false), "{letter:?}");
    app.finish();
    let saved = app.item(Ask::About { id: letter.id });
    assert!(saved.uploaded && saved.edition == letter.edition && saved.about != letter.about);

    let (folder, name) = (Some(plans.id), Some("Old.txt".to_owned()));
    let (from, modified) = (Some(app.file("second")), Some(1_700_000_001_000));
    let moved = app.item(Ask::Change { id: letter.id, edition: letter.edition, folder, name, from, modified });
    assert_eq!((moved.parent, moved.name.as_str(), moved.size), (plans.id, "Old.txt", 6));
    app.finish();
    assert_eq!(server.control.read("/Plans/Old.txt").unwrap(), "second");
    assert_eq!(app.list(plans.id).iter().map(|item| item.id).collect::<Vec<_>>(), [letter.id]);

    let news = app.news(start).unwrap();
    assert_eq!(news.changed.iter().map(|item| item.id).collect::<Vec<_>>(), [plans.id, letter.id]);
    assert!(news.gone.is_empty() && !news.more);
    assert_eq!(app.news(1 << 40), None);

    // What the system knows is older than what is here.
    assert_eq!(code(app.ask(Ask::Delete { id: letter.id, edition: letter.edition, all: false })), "newer");
    assert_eq!(code(app.ask(Ask::Delete { id: plans.id, edition: 0, all: false })), "refused");
    assert!(matches!(app.ask(Ask::Delete { id: plans.id, edition: 0, all: true }), Ok(Reply::Done)));
    assert!(matches!(app.ask(Ask::Delete { id: plans.id, edition: 0, all: true }), Ok(Reply::Done)));
    app.finish();
    assert!(server.control.all().is_empty());
    assert!(app.news(news.until).unwrap().gone.contains(&plans.id));

    assert_eq!(code(app.ask(Ask::About { id: letter.id })), "absent");
    assert_eq!(code(app.ask(create(".DS_Store", "x"))), "stays");
    // The same goes for what a person has excluded, as long as the server does not have it.
    assert_eq!(code(app.ask(create("Linux.iso", "x"))), "stays");
    let folder = || Ask::CreateFolder { folder: root.id, name: "node_modules".to_owned() };
    assert_eq!(code(app.ask(folder())), "stays");
    server.control.create_folder("/node_modules");
    assert!(app.item(folder()).uploaded);
    let nowhere = Desk { socket: app.desk.socket.clone(), location: "8".to_owned() };
    assert_eq!(code(nowhere.ask(Ask::Latest, &Call::default(), |_| {})), "unknown");
}

#[test]
fn a_part_arrives_and_a_transfer_can_be_taken_back() {
    let server = TestServer::local().unwrap();
    let app = App::new(&server);
    let name = BIG.trim_start_matches('/');
    let find = |folder: u64, name: &str| app.list(folder).into_iter().find(|item| item.name == name).unwrap();
    let film = name.split('/').fold(app.item(Ask::About { id: Files::ROOT }), |folder, name| find(folder.id, name));
    let (start, to) = (BIG_SIZE / 2, app.dir.path().join("out"));
    let size = 64 << 20;
    let part = Ask::Fetch { id: film.id, start, end: start + size, to: to.clone() };
    let mut told = 0;
    app.desk.ask(part, &Call::default(), |bytes| told = bytes).unwrap();
    assert!(told <= size);
    let mut expected = vec![0; 1_000];
    content::fill(BIG, start + size - 1_000, &mut expected);
    assert!(fs::read(&to).unwrap().ends_with(&expected));

    let (call, before) = (Arc::new(Call::default()), Instant::now());
    let stop = call.clone();
    let stopper = thread::spawn(move || {
        thread::sleep(Duration::from_millis(100));
        stop.cancel();
    });
    let all = Ask::Fetch { id: film.id, start: 0, end: BIG_SIZE, to: app.dir.path().join("all") };
    assert_eq!(code(app.desk.ask(all, &call, |_| {})), "cancelled");
    assert!(before.elapsed() < Duration::from_secs(2));
    stopper.join().unwrap();
    // Cancelled before it began.
    assert_eq!(code(app.desk.ask(Ask::Latest, &call, |_| {})), "cancelled");
}

#[test]
fn without_the_app_there_is_a_clear_answer() {
    let server = TestServer::empty().unwrap();
    let app = App::new(&server);
    let App { runtime, desk, dir, files } = app;
    drop(files);
    runtime.shutdown_timeout(Duration::from_secs(5));
    assert_eq!(code(desk.ask(Ask::Latest, &Call::default(), |_| {})), "asleep");
    fs::remove_file(&desk.socket).unwrap();
    assert_eq!(code(desk.ask(Ask::Latest, &Call::default(), |_| {})), "asleep");
    drop(dir);
}
