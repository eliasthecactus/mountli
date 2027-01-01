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

/// Where Mountli keeps the files of a test, next to the folder that shows them.
fn data(folder: &Path) -> PathBuf {
    folder.with_file_name("Data")
}

impl Mounted {
    fn new(server: &TestServer, folder: &Path) -> Self {
        let mut program = Command::new(env!("CARGO_BIN_EXE_mountli"))
            .args(["mount", &server.address()])
            .arg(folder)
            .env("MOUNTLI_DIR", data(folder))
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
    let start = Instant::now();
    compare(&mut File::open(mounted.path(BIG)).unwrap(), BIG, middle, 1_000);
    let asked = server.control.asked(BIG);
    println!("reading 1 kB in the middle took {:?} and asked for {asked:?}", start.elapsed());
    // Not on Windows: there, the whole file has to come first. docs/develop/systems.md says why.
    if cfg!(windows) {
        assert!(server.control.sent() <= BIG_SIZE, "{} bytes were sent", server.control.sent());
        return;
    }
    assert!(asked.iter().all(|range| range.start > middle - (1 << 20)), "{asked:?}");
    assert!(server.control.sent() < 16 << 20, "{} bytes were sent", server.control.sent());
}

/// Starts a program that reads the big file, and returns when it is in the middle of it.
fn reading(server: &TestServer, mounted: &Mounted) -> thread::JoinHandle<std::io::Result<()>> {
    let big = mounted.path(BIG);
    let reader = thread::spawn(move || {
        let mut file = File::open(big)?;
        let mut piece = vec![0; 1 << 20];
        while file.read(&mut piece)? > 0 {}
        Ok(())
    });
    let start = Instant::now();
    while server.control.sent() < 20 << 20 {
        assert!(start.elapsed() < Duration::from_secs(30), "nothing arrives");
        thread::sleep(Duration::from_millis(1));
    }
    reader
}

#[test]
fn a_server_that_disappears_is_an_error_and_not_a_freeze() {
    let (server, (_dir, folder)) = (TestServer::local().unwrap(), place());
    let mounted = Mounted::new(&server, &folder);
    let reader = reading(&server, &mounted);
    server.control.fall_silent();
    assert!(server.control.sent() < BIG_SIZE, "the file was complete too early");
    let start = Instant::now();
    let answer = within(Duration::from_secs(60), move || reader.join().unwrap());
    println!("the program got its error after {:?}: {answer:?}", start.elapsed());
    assert!(answer.is_err());
    // The rest of the system does not notice.
    let parent = folder.parent().unwrap().to_owned();
    within(Duration::from_secs(5), move || fs::read_dir(parent).unwrap().count());
    server.control.come_back();
    thread::sleep(Duration::from_secs(4));
    let (big, far) = (mounted.path(BIG), BIG_SIZE - (5 << 20));
    // Windows needs the rest of the file for this.
    let limit = Duration::from_secs(if cfg!(windows) { 60 } else { 20 });
    within(limit, move || compare(&mut File::open(big).unwrap(), BIG, far, 1 << 20));
}

#[test]
fn a_crash_in_the_middle_of_a_transfer_leaves_a_usable_system() {
    let (server, (_dir, folder)) = (TestServer::local().unwrap(), place());
    let mut mounted = Mounted::new(&server, &folder);
    let reader = reading(&server, &mounted);
    let start = Instant::now();
    mounted.crash();
    assert!(server.control.sent() < BIG_SIZE, "the file was complete too early");
    println!("the process was gone after {:?}", start.elapsed());
    let answer = within(Duration::from_secs(70), move || reader.join().unwrap());
    println!("the reading program got its error after {:?}: {answer:?}", start.elapsed());
    assert!(answer.is_err());
    let parent = folder.parent().unwrap().to_owned();
    within(Duration::from_secs(5), move || fs::read_dir(parent).unwrap().count());

    let again = Mounted::new(&server, &folder);
    assert_eq!(fs::read_dir(again.path(MANY)).unwrap().count(), MANY_COUNT);
    compare(&mut File::open(again.path(BIG)).unwrap(), BIG, 100 << 20, 1 << 20);
}

/// Copies a file with one of the ways in which programs do it. Each of them works differently inside.
fn copy(way: &'static str, from: PathBuf, to: PathBuf) {
    let start = Instant::now();
    within(Duration::from_secs(120), move || {
        let line = match way {
            // On Windows, this is CopyFileEx, like most programs use it.
            "fs::copy" => {
                fs::copy(from, to).unwrap();
                return;
            }
            "Copy-Item" => "Copy-Item -ErrorAction Stop $env:FROM $env:TO",
            "robocopy" => {
                "robocopy (Split-Path $env:FROM) (Split-Path $env:TO) (Split-Path -Leaf $env:FROM) /R:0; \
                 if ($LASTEXITCODE -lt 8) { exit 0 }; exit 1"
            }
            "Explorer" => {
                "(New-Object -ComObject Shell.Application).Namespace((Split-Path $env:TO)).CopyHere($env:FROM, 1556)"
            }
            _ => panic!("{way}"),
        };
        let output = Command::new("powershell")
            .args(["-NoProfile", "-Command", line])
            .env("FROM", from)
            .env("TO", to)
            .output()
            .unwrap();
        let text = String::from_utf8_lossy(&output.stdout) + String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{way}: {text}");
    });
    println!("{way} took {:?}", start.elapsed());
}

/// A copy of a file that is still on the server.
fn copied_out(way: &'static str) {
    let (server, (_dir, folder)) = (TestServer::local().unwrap(), place());
    let mounted = Mounted::new(&server, &folder);
    let to = folder.with_file_name("Outside");
    fs::create_dir(&to).unwrap();
    let to = to.join(BIG.trim_start_matches('/'));
    copy(way, mounted.path(BIG), to.clone());
    assert_eq!(fs::metadata(&to).unwrap().len(), BIG_SIZE);
    compare(&mut File::open(to).unwrap(), BIG, 0, BIG_SIZE);
}

#[test]
fn a_gigabyte_is_copied_out_by_the_system() {
    copied_out("fs::copy");
}

#[cfg(windows)]
#[test]
fn a_gigabyte_is_copied_out_by_powershell() {
    copied_out("Copy-Item");
}

#[cfg(windows)]
#[test]
fn a_gigabyte_is_copied_out_by_robocopy() {
    copied_out("robocopy");
}

#[cfg(windows)]
#[test]
fn a_gigabyte_is_copied_out_by_explorer() {
    copied_out("Explorer");
}

/// For now, such a file stays on this computer. It only must not hang or change.
#[cfg(windows)]
#[test]
fn a_file_can_be_copied_into_the_folder() {
    let (server, (_dir, folder)) = (TestServer::local().unwrap(), place());
    let mounted = Mounted::new(&server, &folder);
    let outside = folder.with_file_name("Outside");
    fs::create_dir(&outside).unwrap();
    let mut content = vec![0; 30 << 20];
    content::fill(BIG, 0, &mut content);
    for (number, way) in ["fs::copy", "Copy-Item", "robocopy", "Explorer"].into_iter().enumerate() {
        let name = format!("Copy {number}.bin");
        let from = outside.join(&name);
        fs::write(&from, &content).unwrap();
        copy(way, from, mounted.path("/Notes").join(&name));
        assert!(fs::read(mounted.path("/Notes").join(&name)).unwrap() == content, "{way}");
    }
}

/// Waits until the server has exactly this.
#[cfg(target_os = "linux")]
fn arrives(server: &TestServer, path: &str, content: Option<&[u8]>) {
    let start = Instant::now();
    while server.control.read(path).as_deref() != content {
        assert!(start.elapsed() < Duration::from_secs(20), "{path} did not arrive");
        thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(target_os = "linux")]
fn shell(folder: &Path, script: &str) -> String {
    let output = Command::new("sh").args(["-ec", script]).current_dir(folder).output().unwrap();
    assert!(output.status.success(), "{script}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8(output.stdout).unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn what_programs_write_arrives_on_the_server() {
    let (server, (_dir, folder)) = (TestServer::empty().unwrap(), place());
    let mounted = Mounted::new(&server, &folder);
    shell(
        &folder,
        "mkdir -p Work/Plans && echo one > Work/a.txt && echo two >> Work/a.txt && cp Work/a.txt Work/Plans/b.txt",
    );
    arrives(&server, "/Work/a.txt", Some(b"one\ntwo\n"));
    arrives(&server, "/Work/Plans/b.txt", Some(b"one\ntwo\n"));

    // How editors save: a new file takes the place of the old one.
    shell(&folder, "echo three > Work/.a.new && mv Work/.a.new Work/a.txt && mv Work/Plans Work/Ideas");
    arrives(&server, "/Work/a.txt", Some(b"three\n"));
    arrives(&server, "/Work/Ideas/b.txt", Some(b"one\ntwo\n"));
    arrives(&server, "/Work/Plans/b.txt", None);

    let big = vec![7_u8; 30 << 20];
    fs::write(mounted.path("/big.bin"), &big).unwrap();
    assert_eq!(fs::metadata(mounted.path("/big.bin")).unwrap().len(), big.len() as u64);
    arrives(&server, "/big.bin", Some(&big));

    shell(&folder, "rm -r Work big.bin && test -z \"$(ls -A)\"");
    arrives(&server, "/Work/a.txt", None);
    arrives(&server, "/big.bin", None);
}

#[cfg(target_os = "linux")]
#[test]
fn ordinary_programs_work_in_the_folder() {
    let (server, (_dir, folder)) = (TestServer::empty().unwrap(), place());
    let _mounted = Mounted::new(&server, &folder);
    // Git makes many small files, locks them, renames them and reads them back through memory.
    let git = "git -c init.defaultBranch=main init -q . && seq 1 2000 > numbers && git add . \
        && git -c user.name=Test -c user.email=test@example.ch commit -qm one && seq 1 3000 > numbers \
        && git -c user.name=Test -c user.email=test@example.ch commit -qam two && git fsck --strict \
        && git log --format=%s";
    assert_eq!(shell(&folder, git), "two\none\n");
    assert_eq!(shell(&folder, "tar -cf all.tar numbers && tar -xOf all.tar numbers | wc -l").trim(), "3000");
    assert_eq!(
        shell(&folder, "touch -d 2020-02-03T04:05:06Z numbers && date -u -r numbers +%Y%m%d").trim(),
        "20200203"
    );
    shell(
        &folder,
        "! mv -T .git numbers 2>/dev/null; mkdir full empty; touch full/x; ! rmdir full 2>/dev/null; rmdir empty",
    );
    shell(&folder, "truncate -s 5 numbers && test \"$(cat numbers)\" = \"$(printf '1\\n2\\n3')\"");
}

#[cfg(target_os = "linux")]
#[test]
fn changes_survive_a_crash_and_a_time_without_a_network() {
    let (server, (_dir, folder)) = (TestServer::empty().unwrap(), place());
    server.control.write("/known.txt", "known");
    let mut mounted = Mounted::new(&server, &folder);
    assert_eq!(fs::read(mounted.path("/known.txt")).unwrap(), b"known");
    server.control.fall_silent();
    fs::write(mounted.path("/offline.txt"), "written without a network").unwrap();
    within(Duration::from_secs(5), {
        let path = mounted.path("/known.txt");
        move || assert_eq!(fs::read(path).unwrap(), b"known")
    });
    thread::sleep(Duration::from_millis(500));
    mounted.crash();
    drop(mounted);
    server.control.come_back();
    let again = Mounted::new(&server, &folder);
    assert_eq!(fs::read(again.path("/offline.txt")).unwrap(), b"written without a network");
    arrives(&server, "/offline.txt", Some(b"written without a network"));
}

#[cfg(target_os = "linux")]
#[test]
fn changes_from_elsewhere_show_up() {
    let (server, (_dir, folder)) = (TestServer::empty().unwrap(), place());
    server.control.write("/shared.txt", "first");
    let mounted = Mounted::new(&server, &folder);
    assert_eq!(fs::read(mounted.path("/shared.txt")).unwrap(), b"first");
    server.control.write("/shared.txt", "second version");
    server.control.write("/new.txt", "new");
    let start = Instant::now();
    while fs::read(mounted.path("/shared.txt")).unwrap() != b"second version" || !mounted.path("/new.txt").exists() {
        assert!(start.elapsed() < Duration::from_secs(20), "the folder still shows the old files");
        thread::sleep(Duration::from_millis(200));
    }
}
