#![allow(clippy::unwrap_used)]

use std::time::{Duration, Instant};

use mountli_storage::{Access, Error, Expect, Progress, Provider, Secrets, Source, Space, Speed, Storage, Target};
use mountli_testserver::{
    Fault, TestServer,
    content::{self, BIG, BIG_SIZE, MANY, MANY_COUNT, ODD},
};

fn connect(server: &TestServer) -> Storage {
    let target = Target::new(Provider::WebDav, &[("address", &server.address())]);
    Storage::new(&target, &Secrets::default()).unwrap()
}

fn expected(path: &str, offset: u64, count: usize) -> Vec<u8> {
    let mut bytes = vec![0; count];
    content::fill(path, offset, &mut bytes);
    bytes
}

#[tokio::test]
async fn a_folder_shows_everything_in_it_and_not_itself() {
    let server = TestServer::local().unwrap();
    let storage = connect(&server);
    let first = storage.list("/").await.unwrap();
    let mut names: Vec<_> = first.iter().map(|entry| (entry.name.as_str(), entry.folder)).collect();
    names.sort();
    let odd = ODD.trim_start_matches('/');
    assert_eq!(
        names,
        [("Big film.mov", false), ("Empty.txt", false), (odd, false), ("Many files", true), ("Notes", true)]
    );
    let big = first.iter().find(|entry| entry.name == "Big film.mov").unwrap();
    assert_eq!(big.size, BIG_SIZE);
    assert!(big.modified.is_some());
    assert_eq!(storage.list(MANY).await.unwrap().len(), MANY_COUNT);
    assert_eq!(storage.list("/Not there").await.unwrap_err(), Error::Absent);
}

#[tokio::test]
async fn odd_names_can_be_read() {
    let server = TestServer::local().unwrap();
    let mut file = connect(&server).open(ODD, 4_321, None);
    // The mounts read in tasks, so it has to work there as well.
    let content = tokio::spawn(async move { file.read(0..10_000).await }).await.unwrap();
    assert_eq!(content.unwrap(), expected(ODD, 0, 4_321));
}

#[tokio::test]
async fn a_jump_fetches_only_what_is_there() {
    let server = TestServer::local().unwrap();
    let mut file = connect(&server).open(BIG, BIG_SIZE, None);
    let middle = BIG_SIZE / 2 + 5;
    assert_eq!(file.read(middle..middle + 1_000).await.unwrap(), expected(BIG, middle, 1_000));
    let end = BIG_SIZE - 10;
    assert_eq!(file.read(end..BIG_SIZE + 90).await.unwrap(), expected(BIG, end, 10));
    let asked = server.control.asked(BIG);
    assert_eq!(asked, [middle..middle + (1 << 20), end..BIG_SIZE]);
}

#[tokio::test]
async fn a_long_run_needs_few_requests() {
    let server = TestServer::local().unwrap();
    let mut file = connect(&server).open(BIG, BIG_SIZE, None);
    let step = 128 * 1024;
    for n in 0..512 {
        assert_eq!(file.read(n * step..(n + 1) * step).await.unwrap(), expected(BIG, n * step, step as usize));
    }
    assert!(server.control.asked(BIG).len() <= 7, "{:?}", server.control.asked(BIG));
}

#[tokio::test]
async fn a_silent_server_is_an_error_and_not_a_wait_without_end() {
    let server = TestServer::local().unwrap();
    let storage = connect(&server);
    let mut file = storage.open(BIG, BIG_SIZE, None);
    file.read(0..1_000).await.unwrap();
    server.control.fall_silent();
    let start = Instant::now();
    let far = BIG_SIZE / 2;
    let (part, list) = tokio::join!(file.read(far..far + 1_000), storage.list("/"));
    assert!(matches!(part, Err(Error::Unreachable(_))), "{part:?}");
    assert!(matches!(list, Err(Error::Unreachable(_))), "{list:?}");
    assert!(start.elapsed() < Duration::from_secs(45), "{:?}", start.elapsed());
    // Whoever asks again right away does not wait again.
    let again = Instant::now();
    assert!(file.read(far..far + 1_000).await.is_err());
    assert!(again.elapsed() < Duration::from_secs(1), "{:?}", again.elapsed());
    server.control.come_back();
    tokio::time::sleep(Duration::from_secs(4)).await;
    assert_eq!(file.read(far..far + 1_000).await.unwrap(), expected(BIG, far, 1_000));
}

/// A small server at home can need this long for a tiny file when it is busy.
#[tokio::test]
async fn a_busy_server_gets_more_time_for_a_change() {
    let server = TestServer::empty().unwrap();
    let storage = connect(&server);
    server.control.fail([Fault::Busy(Duration::from_secs(20))]);
    let start = Instant::now();
    storage.create_folder("/New").await.unwrap();
    assert!(start.elapsed() >= Duration::from_secs(20));
}

#[tokio::test]
async fn both_directions_keep_to_their_limit() {
    let server = TestServer::empty().unwrap();
    let target = Target::new(Provider::WebDav, &[("address", &server.address())]);
    let speed = Speed::default();
    let access = Access { speed: speed.clone(), ..Access::default() };
    let storage = Storage::with(&target, &Secrets::default(), &access).unwrap();
    let content = vec![7; 2 << 20];
    let send = async |name: &str| {
        let start = Instant::now();
        let source = Source::bytes(content.clone());
        let entry = storage.replace(name, &Expect::Absent, &source, &Progress::default()).await.unwrap();
        assert_eq!(entry.size, 2 << 20);
        start.elapsed()
    };
    speed.set(2 << 20, 0);
    let slow = send("/Slow.bin").await;
    assert!(slow > Duration::from_millis(800), "{slow:?}");

    speed.set(0, 2 << 20);
    let start = Instant::now();
    let read = storage.open("/Slow.bin", 2 << 20, None).read(0..2 << 20).await.unwrap();
    assert!(read == content && start.elapsed() > Duration::from_millis(600), "{:?}", start.elapsed());
    assert!(send("/Fast.bin").await < slow, "the limit for the other direction does not count");
}

#[tokio::test]
async fn the_room_is_only_known_if_the_server_says_it() {
    let server = TestServer::local().unwrap();
    let storage = connect(&server);
    assert_eq!(storage.space().await, Ok(None));
    server.control.limit(70, 30);
    assert_eq!(storage.space().await, Ok(Some(Space { free: 70, total: 100 })));
}
