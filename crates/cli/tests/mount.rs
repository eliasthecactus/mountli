//! Proves that a location really is a folder on this system: the real program, the real mount, and ordinary programs'
//! ways to read files. The conditions are in docs/develop/systems.md.

#![cfg(any(target_os = "linux", windows))]
#![allow(clippy::unwrap_used)]

use std::{
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{Mutex, MutexGuard, PoisonError, mpsc},
    thread,
    time::{Duration, Instant},
};

use mountli_testserver::{
    TestServer,
    content::{self, BIG, BIG_SIZE, MANY, MANY_COUNT, ODD},
};

struct Mounted {
    program: Child,
    folder: PathBuf,
}

impl Mounted {
    fn new(server: &TestServer, folder: &Path) -> Self {
        let mut program = Command::new(env!("CARGO_BIN_EXE_mountli"))
            .args(["mount", &server.address()])
            .arg(folder)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut lines = BufReader::new(program.stdout.take().unwrap()).lines();
        assert!(lines.any(|line| line.unwrap().starts_with("Your files are in")), "the mount did not start");
        Self { program, folder: folder.to_owned() }
    }

    fn path(&self, path: &str) -> PathBuf {
        self.folder.join(path.trim_start_matches('/'))
    }

    /// Ends the program without giving it a chance to clean up, like a crash.
    fn crash(&mut self) {
        self.program.kill().unwrap();
        self.program.wait().unwrap();
    }
}

impl Drop for Mounted {
    fn drop(&mut self) {
        let _ = self.program.kill();
        let _ = self.program.wait();
        let _ = Command::new(env!("CARGO_BIN_EXE_mountli")).arg("unmount").arg(&self.folder).output();
    }
}

/// Where a test has its folder. One test after the other, as Mountli itself mounts one folder after the other, and
/// because they measure times.
struct Place {
    _dir: tempfile::TempDir,
    _done: mpsc::Sender<()>,
    _alone: MutexGuard<'static, ()>,
}

fn place() -> (Place, PathBuf) {
    static ALONE: Mutex<()> = Mutex::new(());
    const LONGEST: Duration = Duration::from_secs(200);
    let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("Mountli");
    let name = thread::current().name().unwrap_or_default().to_owned();
    // If the system itself hangs, not even a panic gets through. Then the whole run ends instead of waiting for hours.
    let (done, waiting) = mpsc::channel::<()>();
    thread::spawn(move || {
        if waiting.recv_timeout(LONGEST) == Err(mpsc::RecvTimeoutError::Timeout) {
            eprintln!("{name} hangs for more than {LONGEST:?}");
            std::process::abort();
        }
    });
    (Place { _dir: dir, _done: done, _alone: alone }, folder)
}

/// Compares every byte from `offset` on with what the server invented.
fn compare(file: &mut File, path: &str, offset: u64, count: u64) {
    file.seek(SeekFrom::Start(offset)).unwrap();
    let (mut found, mut expected) = (vec![0; 1 << 20], vec![0; 1 << 20]);
    let mut at = offset;
    while at < offset + count {
        let piece = (offset + count - at).min(found.len() as u64) as usize;
        file.read_exact(&mut found[..piece]).unwrap();
        content::fill(path, at, &mut expected[..piece]);
        assert!(found[..piece] == expected[..piece], "wrong content after byte {at}");
        at += piece as u64;
    }
}

/// Does the work on a thread, so that a hanging system fails the test instead of stopping it.
fn within<T: Send + 'static>(limit: Duration, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || sender.send(work()));
    receiver.recv_timeout(limit).unwrap_or_else(|_| panic!("no answer within {limit:?}"))
}

#[test]
fn a_folder_with_a_thousand_files_appears_at_once() {
    let (server, (_dir, folder)) = (TestServer::local().unwrap(), place());
    let mounted = Mounted::new(&server, &folder);
    let many = mounted.path(MANY);
    let start = Instant::now();
    let entries: Vec<_> = fs::read_dir(&many).unwrap().map(|entry| entry.unwrap()).collect();
    let bytes: u64 = entries.iter().map(|entry| entry.metadata().unwrap().len()).sum();
    let took = start.elapsed();
    println!("listing {MANY_COUNT} files with their sizes took {took:?}");
    assert_eq!(entries.len(), MANY_COUNT);
    assert_eq!(bytes, (1..=MANY_COUNT as u64).map(|n| 1_000 + n).sum::<u64>());
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert_eq!(server.control.sent(), 0, "a listing must not read files");
}

#[test]
fn names_and_small_files_arrive_unchanged() {
    let (server, (_dir, folder)) = (TestServer::local().unwrap(), place());
    let mounted = Mounted::new(&server, &folder);
    let mut names: Vec<_> =
        fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    assert_eq!(names, ["Big film.mov", "Empty.txt", ODD.trim_start_matches('/'), "Many files", "Notes"]);
    compare(&mut File::open(mounted.path(ODD)).unwrap(), ODD, 0, 4_321);
    compare(&mut File::open(mounted.path("/Notes/Deep.txt")).unwrap(), "/Notes/Deep.txt", 0, 100_000);
    assert_eq!(fs::read(mounted.path("/Empty.txt")).unwrap(), b"");
    assert_eq!(fs::metadata(mounted.path("/Nothing")).unwrap_err().kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn a_gigabyte_is_copied_without_a_mistake() {
    let (server, (_dir, folder)) = (TestServer::local().unwrap(), place());
    let mounted = Mounted::new(&server, &folder);
    let mut file = File::open(mounted.path(BIG)).unwrap();
    assert_eq!(file.metadata().unwrap().len(), BIG_SIZE);
    let start = Instant::now();
    compare(&mut file, BIG, 0, BIG_SIZE);
    println!("reading 1 GB took {:?} in {} requests", start.elapsed(), server.control.asked(BIG).len());
    // Windows reads ahead on several threads, so a few pieces may come twice there.
    let limit = if cfg!(windows) { BIG_SIZE + BIG_SIZE / 10 } else { BIG_SIZE };
    assert!(server.control.sent() <= limit, "{} bytes were sent", server.control.sent());
}

#[test]
fn the_middle_of_a_file_does_not_need_its_beginning() {
    let (server, (_dir, folder)) = (TestServer::local().unwrap(), place());
    let mounted = Mounted::new(&server, &folder);
    let middle = BIG_SIZE / 2 + 12_345;
    compare(&mut File::open(mounted.path(BIG)).unwrap(), BIG, middle, 1_000);
    let asked = server.control.asked(BIG);
    println!("reading 1 kB in the middle asked for {asked:?}");
    assert!(asked.iter().all(|range| range.start > middle - (1 << 20)), "{asked:?}");
    assert!(server.control.sent() < 16 << 20, "{} bytes were sent", server.control.sent());
}

#[test]
fn a_server_that_disappears_is_an_error_and_not_a_freeze() {
    let (server, (_dir, folder)) = (TestServer::local().unwrap(), place());
    let mounted = Mounted::new(&server, &folder);
    let big = mounted.path(BIG);
    let mut file = File::open(&big).unwrap();
    compare(&mut file, BIG, 0, 20 << 20);
    server.control.fall_silent();
    let start = Instant::now();
    let answer = within(Duration::from_secs(60), move || {
        let mut rest = Vec::new();
        file.read_to_end(&mut rest).map(|_| ())
    });
    println!("the program got its error after {:?}: {answer:?}", start.elapsed());
    assert!(answer.is_err());
    // The rest of the system does not notice.
    let parent = folder.parent().unwrap().to_owned();
    within(Duration::from_secs(5), move || fs::read_dir(parent).unwrap().count());
    server.control.come_back();
    thread::sleep(Duration::from_secs(4));
    let far = BIG_SIZE - (5 << 20);
    within(Duration::from_secs(20), move || compare(&mut File::open(big).unwrap(), BIG, far, 1 << 20));
}

#[test]
fn a_crash_in_the_middle_of_a_transfer_leaves_a_usable_system() {
    let (server, (_dir, folder)) = (TestServer::local().unwrap(), place());
    let mut mounted = Mounted::new(&server, &folder);
    let mut file = File::open(mounted.path(BIG)).unwrap();
    let mut file = within(Duration::from_secs(30), move || {
        compare(&mut file, BIG, 0, 20 << 20);
        file
    });
    let (reading, started) = mpsc::channel();
    let reader = thread::spawn(move || {
        let _ = reading.send(());
        let mut piece = vec![0; 1 << 20];
        while file.read(&mut piece)? > 0 {}
        Ok::<_, std::io::Error>(())
    });
    started.recv().unwrap();
    mounted.crash();
    let answer = within(Duration::from_secs(70), move || reader.join().unwrap());
    println!("the reading program got: {answer:?}");
    assert!(answer.is_err());
    let parent = folder.parent().unwrap().to_owned();
    within(Duration::from_secs(5), move || fs::read_dir(parent).unwrap().count());

    let again = Mounted::new(&server, &folder);
    assert_eq!(fs::read_dir(again.path(MANY)).unwrap().count(), MANY_COUNT);
    compare(&mut File::open(again.path(BIG)).unwrap(), BIG, 100 << 20, 1 << 20);
}

#[cfg(target_os = "linux")]
#[test]
fn nothing_can_be_changed_yet() {
    let (server, (_dir, folder)) = (TestServer::local().unwrap(), place());
    let mounted = Mounted::new(&server, &folder);
    assert_eq!(fs::write(mounted.path("/New.txt"), b"x").unwrap_err().kind(), std::io::ErrorKind::ReadOnlyFilesystem);
    assert!(fs::remove_file(mounted.path(BIG)).is_err());
}
