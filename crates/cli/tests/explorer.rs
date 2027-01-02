//! The folders of Mountli on Windows, with the real program, the real folder, and what ordinary programs do with it.
#![cfg(windows)]
#![allow(clippy::unwrap_used)]

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    os::windows::fs::{FileExt, OpenOptionsExt},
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
use tempfile::TempDir;

const NAME: &str = "Work";

/// One location, its folder, and its server.
struct Windows {
    program: Option<Child>,
    folder: PathBuf,
    server: TestServer,
    data: TempDir,
    _done: mpsc::Sender<()>,
    _alone: MutexGuard<'static, ()>,
}

fn soon(what: &str, seconds: u64, fits: impl Fn() -> bool) {
    let start = Instant::now();
    while !fits() {
        assert!(start.elapsed() < Duration::from_secs(seconds), "after {seconds} s still not: {what}");
        thread::sleep(Duration::from_millis(50));
    }
    println!("    {what}: {:.1} s", start.elapsed().as_secs_f64());
}

fn mountli(data: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mountli"));
    command.env("MOUNTLI_DIR", data.join("Data"));
    command.env("MOUNTLI_KEY_FILE", data.join("key"));
    command.env("MOUNTLI_FOLDERS", data.join("Mountli"));
    command.env("MOUNTLI_PASSWORD", "");
    command
}

/// Shows where every thread of a program is, if this computer has the tool for it.
fn look_into(program: u32) {
    let debugger = r"C:\Program Files (x86)\Windows Kits\10\Debuggers\x64\cdb.exe";
    let look = ["-pv", "-p", &program.to_string(), "-c", "~*kn 60;q"].map(str::to_owned);
    match Command::new(debugger).args(look).stdin(Stdio::null()).output() {
        Ok(output) => println!("{}", String::from_utf8_lossy(&output.stdout)),
        Err(error) => println!("    no debugger: {error}"),
    }
}

impl Windows {
    fn new(server: TestServer) -> Self {
        Self::with(server, &[])
    }

    fn with(server: TestServer, options: &[&str]) -> Self {
        static ALONE: Mutex<()> = Mutex::new(());
        const LONGEST: Duration = Duration::from_secs(240);
        let alone = ALONE.lock().unwrap_or_else(PoisonError::into_inner);
        let data = tempfile::tempdir().unwrap();
        // If the system itself hangs, not even a panic gets through. Then the whole run ends instead of waiting.
        let name = thread::current().name().unwrap_or_default().to_owned();
        let (done, waiting) = mpsc::channel::<()>();
        thread::spawn(move || {
            if waiting.recv_timeout(LONGEST) == Err(mpsc::RecvTimeoutError::Timeout) {
                eprintln!("{name} hangs for more than {LONGEST:?}");
                std::process::abort();
            }
        });
        let address = format!("address={}", server.address());
        let added = mountli(data.path()).args(["add", NAME, "webdav", &address]).args(options).output().unwrap();
        assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));
        let mut windows = Self { program: None, folder: PathBuf::new(), server, data, _done: done, _alone: alone };
        windows.start();
        windows
    }

    fn start(&mut self) {
        let mut program = mountli(self.data.path()).arg("run").stdout(Stdio::piped()).spawn().unwrap();
        let lines = BufReader::new(program.stdout.take().unwrap()).lines().map(|line| line.unwrap());
        self.program = Some(program);
        let start = format!("{NAME}: ");
        for line in lines {
            if let Some(folder) = line.strip_prefix(&start) {
                self.folder = folder.into();
            } else if line.contains("folders are there") {
                assert!(line.starts_with("1 "), "{line}");
                return;
            }
        }
        panic!("the program has ended");
    }

    /// Ends the program without giving it a chance to clean up, like a crash.
    fn stop(&mut self) {
        let mut program = self.program.take().unwrap();
        program.kill().unwrap();
        program.wait().unwrap();
    }

    fn at(&self, path: &str) -> PathBuf {
        self.folder.join(path.trim_start_matches('/').replace('/', "\\"))
    }

    /// Reads a file that has to be there.
    fn has(&self, path: &str, text: &str) {
        assert_eq!(fs::read_to_string(self.at(path)).unwrap(), text, "{path}");
    }

    fn there(&self, path: &str, text: &str) -> bool {
        self.server.control.read(path).is_some_and(|content| content == text)
    }

    fn reads(&self, path: &str, text: &str) -> bool {
        fs::read_to_string(self.at(path)).is_ok_and(|found| found == text)
    }

    /// Every file on the server with its text, without the parts of an upload that was interrupted.
    fn texts(&self) -> BTreeMap<String, String> {
        let all = self.server.control.all().into_iter().filter(|(path, _)| !path.contains("/.mountli-"));
        all.filter_map(|(path, text)| Some((path, String::from_utf8(text?.to_vec()).unwrap()))).collect()
    }

    fn names(&self, path: &str) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.at(path))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Windows {
    fn drop(&mut self) {
        if let Some(mut program) = self.program.take() {
            if thread::panicking() {
                println!("    the program itself: {:?}", program.try_wait());
                look_into(program.id());
            }
            let _ = program.kill();
            let _ = program.wait();
        }
        let removed = mountli(self.data.path()).args(["remove", NAME, "--force"]).output().unwrap();
        println!("    removed: {}", String::from_utf8_lossy(&removed.stderr).trim());
    }
}

/// What Explorer does for "Always keep on this device" and "Free up space".
fn attrib(options: &[&str], path: &Path) {
    let output = Command::new("attrib").args(options).arg(path).output().unwrap();
    assert!(output.status.success(), "{output:?}");
}

/// How much space a file takes on the disk.
fn space(path: &Path) -> u64 {
    let script = r#"
        Add-Type -Name Disk -Namespace Win -MemberDefinition '[DllImport("kernel32.dll", CharSet = CharSet.Unicode)]
            public static extern uint GetCompressedFileSizeW(string name, out uint high);'
        $high = 0
        $low = [Win.Disk]::GetCompressedFileSizeW($env:FILE, [ref] $high)
        [uint64] $high * 4294967296 + $low"#;
    let output =
        Command::new("powershell").args(["-NoProfile", "-Command", script]).env("FILE", path).output().unwrap();
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    text.parse().unwrap_or_else(|_| panic!("{output:?}"))
}

#[test]
fn what_programs_do_arrives_on_the_server() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "one");
    server.control.create_folder("/Plans");
    server.control.write("/Plans/Old.txt", "old");
    let windows = Windows::new(server);
    windows.has("Letter.txt", "one");

    fs::write(windows.at("New.txt"), "new").unwrap();
    soon("a new file is on the server", 20, || windows.there("/New.txt", "new"));
    fs::write(windows.at("Letter.txt"), "second").unwrap();
    soon("a change is on the server", 20, || windows.there("/Letter.txt", "second"));
    File::options().append(true).open(windows.at("New.txt")).unwrap().write_all(b" and more").unwrap();
    soon("an addition is on the server", 20, || windows.there("/New.txt", "new and more"));

    fs::create_dir_all(windows.at("Work/2027")).unwrap();
    fs::rename(windows.at("New.txt"), windows.at("Work/2027/Moved.txt")).unwrap();
    soon("a file moves", 20, || windows.there("/Work/2027/Moved.txt", "new and more"));
    fs::rename(windows.at("Plans"), windows.at("Work/Plans")).unwrap();
    soon("a folder moves", 20, || windows.there("/Work/Plans/Old.txt", "old"));
    windows.has("Work/Plans/Old.txt", "old");
    // Moved, and deleted at once.
    fs::write(windows.at("Short.txt"), "short").unwrap();
    soon("another file is there", 20, || windows.there("/Short.txt", "short"));
    fs::rename(windows.at("Short.txt"), windows.at("Shorter.txt")).unwrap();
    thread::sleep(Duration::from_millis(300));
    fs::remove_file(windows.at("Shorter.txt")).unwrap();
    soon("it is gone again", 20, || !windows.texts().contains_key("/Short.txt"));
    assert!(!windows.texts().contains_key("/Shorter.txt"));
    fs::rename(windows.at("Letter.txt"), windows.at("LETTER.txt")).unwrap();
    soon("only the size of the letters changes", 20, || windows.there("/LETTER.txt", "second"));
    fs::remove_file(windows.at("LETTER.txt")).unwrap();
    soon("a file is deleted", 20, || windows.server.control.read("/LETTER.txt").is_none());
    fs::remove_dir_all(windows.at("Work")).unwrap();
    soon("nothing is left", 30, || windows.server.control.all().is_empty());
}

#[test]
fn saving_as_programs_do_is_one_new_version() {
    let server = TestServer::empty().unwrap();
    for name in ["Plain.txt", "Renamed.txt", "Replaced.txt", "Backup.txt", "Office.txt", "Slow.txt", "Unread.txt"] {
        server.control.write(&format!("/{name}"), "one");
    }
    let windows = Windows::new(server);
    for name in ["Plain.txt", "Renamed.txt", "Replaced.txt", "Backup.txt", "Office.txt", "Slow.txt"] {
        windows.has(name, "one");
    }

    // Most write next to it, and then take its place.
    fs::write(windows.at("Renamed.tmp"), "two").unwrap();
    fs::rename(windows.at("Renamed.tmp"), windows.at("Renamed.txt")).unwrap();
    soon("a file takes the place of another", 20, || windows.there("/Renamed.txt", "two"));

    // Word and Notepad++ use ReplaceFile, some with a copy of the old version.
    let script =
        "[IO.File]::WriteAllText($env:NEW, 'two'); [IO.File]::Replace($env:NEW, $env:OLD, [NullString]::Value)";
    let output = Command::new("powershell")
        .args(["-NoProfile", "-Command", script])
        .env("NEW", windows.at("Replaced.tmp"))
        .env("OLD", windows.at("Replaced.txt"))
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    soon("a file is replaced", 20, || windows.there("/Replaced.txt", "two"));

    // Some move the old version away first.
    fs::rename(windows.at("Backup.txt"), windows.at("Backup.txt.bak")).unwrap();
    fs::write(windows.at("Backup.txt"), "two").unwrap();
    fs::remove_file(windows.at("Backup.txt.bak")).unwrap();
    soon("a file with a backup is saved", 20, || windows.there("/Backup.txt", "two"));

    // As Word does it, with a moment of work in between.
    fs::write(windows.at("~WRD0000.tmp"), "two").unwrap();
    thread::sleep(Duration::from_millis(400));
    fs::rename(windows.at("Office.txt"), windows.at("~WRL0001.tmp")).unwrap();
    thread::sleep(Duration::from_millis(400));
    fs::rename(windows.at("~WRD0000.tmp"), windows.at("Office.txt")).unwrap();
    thread::sleep(Duration::from_millis(400));
    fs::remove_file(windows.at("~WRL0001.tmp")).unwrap();
    soon("a file is saved as Word does it", 20, || windows.there("/Office.txt", "two"));

    // A file is not sent before the program has closed it.
    let mut slow = File::create(windows.at("Slow.txt")).unwrap();
    for part in ["a ", "long ", "story"] {
        slow.write_all(part.as_bytes()).unwrap();
        slow.flush().unwrap();
        thread::sleep(Duration::from_secs(2));
    }
    assert!(windows.there("/Slow.txt", "one"));
    drop(slow);
    soon("a slow file is saved", 20, || windows.there("/Slow.txt", "a long story"));

    // Nobody has read it here before.
    fs::write(windows.at("Unread.txt"), "without a look").unwrap();
    soon("a file that nobody has read is replaced", 20, || windows.there("/Unread.txt", "without a look"));

    thread::sleep(Duration::from_secs(3));
    assert_eq!(windows.texts().len(), 7, "{:?}", windows.texts());
    // One for each of the six, and nothing else.
    let changed = windows.server.control.changed();
    assert_eq!(changed.iter().filter(|request| request.starts_with("PUT")).count(), 6, "{changed:?}");
    assert!(!changed.iter().any(|request| request.contains(".tmp")), "{changed:?}");
    assert_eq!(windows.names("").len(), 7, "{:?}", windows.names(""));
}

/// For a moment, the old and the new file are the same one for Mountli. Whenever it ends, both stay.
#[test]
fn an_old_version_that_was_moved_away_stays() {
    const PAUSES: [u64; 6] = [0, 200, 500, 900, 1_300, 2_000];
    let server = TestServer::empty().unwrap();
    for number in 0..PAUSES.len() {
        server.control.write(&format!("/Plan {number}.txt"), format!("old {number}"));
        server.control.write(&format!("/Last year {number}.txt"), format!("older {number}"));
    }
    let mut windows = Windows::new(server);
    for (number, pause) in PAUSES.into_iter().enumerate() {
        let (plan, last) = (format!("Plan {number}.txt"), format!("Last year {number}.txt"));
        windows.has(&plan, &format!("old {number}"));
        windows.has(&last, &format!("older {number}"));
        fs::rename(windows.at(&plan), windows.at(&last)).unwrap();
        // Some programs save several times.
        for part in ["new", "newer", "newest"] {
            fs::write(windows.at(&plan), format!("{part} {number}")).unwrap();
            thread::sleep(Duration::from_millis(pause / 3));
        }
        windows.stop();
        windows.start();
        let start = Instant::now();
        loop {
            // If Mountli ended before it could write down what was there, it keeps the replaced file as well, and the
            // old version gets another name.
            let (here, there) = (inside(&windows.folder), windows.texts());
            let old = there.values().any(|text| *text == format!("old {number}"));
            let new = there.get(&format!("/{plan}")).is_some_and(|text| *text == format!("newest {number}"));
            if old && new && here.as_ref().is_ok_and(|here| *here == there) {
                break;
            }
            let changed = windows.server.control.changed();
            assert!(start.elapsed() < Duration::from_secs(45), "{number}: {here:#?}\n{there:#?}\n{changed:?}");
            thread::sleep(Duration::from_millis(200));
        }
    }
}

#[test]
fn what_others_do_appears_and_nobody_loses_anything() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Folder");
    for (path, text) in [("/Letter.txt", "one"), ("/Gone.txt", "gone"), ("/Folder/Deep.txt", "deep")] {
        server.control.write(path, text);
    }
    server.control.create_folder("/Empty");
    let windows = Windows::new(server);
    windows.has("Letter.txt", "one");
    windows.has("Folder/Deep.txt", "deep");
    windows.server.control.write("/Letter.txt", "from elsewhere");
    windows.server.control.write("/New.txt", "new");
    windows.server.control.remove("/Gone.txt");
    windows.server.control.rename("/Folder", "/Other folder");
    soon("the changes of others appear", 45, || {
        windows.reads("New.txt", "new")
            && !windows.at("Gone.txt").exists()
            && windows.reads("Letter.txt", "from elsewhere")
            && windows.reads("Other folder/Deep.txt", "deep")
            && !windows.at("Folder").exists()
    });

    // Both change the same file at the same time.
    windows.server.control.write("/Letter.txt", "theirs, and longer");
    fs::write(windows.at("Letter.txt"), "mine").unwrap();
    soon("both versions are on the server", 30, || {
        let texts = windows.texts();
        texts.values().any(|text| text == "theirs, and longer") && texts.values().any(|text| text == "mine")
    });
    soon("both versions are in the folder", 45, || {
        let all = fs::read_dir(&windows.folder).unwrap().flatten();
        let texts: Vec<_> = all.filter_map(|entry| fs::read_to_string(entry.path()).ok()).collect();
        texts.iter().any(|text| text == "mine") && texts.iter().any(|text| text == "theirs, and longer")
    });
    assert_eq!(windows.texts()["/Letter.txt"], "theirs, and longer");
    assert!(windows.reads("Letter.txt", "theirs, and longer"), "{:?}", windows.names(""));

    // One deletes what the other changes.
    windows.server.control.remove("/New.txt");
    fs::write(windows.at("New.txt"), "still wanted").unwrap();
    soon("a change is worth more than a deletion", 30, || windows.there("/New.txt", "still wanted"));
}

#[test]
fn a_change_without_the_app_or_the_server_is_sent_later() {
    let server = TestServer::empty().unwrap();
    for name in ["Letter", "Old name", "Old", "Same", "Changed there", "Gone there"] {
        server.control.write(&format!("/{name}.txt"), "one");
    }
    server.control.create_folder("/Folder");
    server.control.write("/Folder/Inside.txt", "inside");
    let mut windows = Windows::new(server);
    for name in windows.names("") {
        assert!(name == "Folder" || windows.reads(&name, "one"), "{name}");
    }
    windows.has("Folder/Inside.txt", "inside");
    windows.server.control.fall_silent();
    fs::write(windows.at("Letter.txt"), "without the server").unwrap();
    thread::sleep(Duration::from_secs(3));
    windows.has("Letter.txt", "without the server");
    windows.server.control.come_back();
    soon("the server has it", 40, || windows.there("/Letter.txt", "without the server"));
    thread::sleep(Duration::from_secs(2));

    windows.stop();
    windows.has("Letter.txt", "without the server");
    fs::write(windows.at("Letter.txt"), "without the app").unwrap();
    fs::write(windows.at("New.txt"), "new").unwrap();
    fs::create_dir(windows.at("New folder")).unwrap();
    fs::write(windows.at("New folder/A.txt"), "a").unwrap();
    fs::rename(windows.at("Old name.txt"), windows.at("New folder/New name.txt")).unwrap();
    fs::remove_file(windows.at("Old.txt")).unwrap();
    fs::rename(windows.at("Folder"), windows.at("Renamed folder")).unwrap();
    fs::write(windows.at("Same.tmp"), "two").unwrap();
    fs::rename(windows.at("Same.tmp"), windows.at("Same.txt")).unwrap();
    windows.server.control.write("/Changed there.txt", "two");
    windows.server.control.write("/New there.txt", "new there");
    windows.server.control.remove("/Gone there.txt");
    thread::sleep(Duration::from_secs(2));
    assert!(!windows.there("/Letter.txt", "without the app"));
    windows.start();
    let expected: BTreeMap<String, String> = [
        ("/Changed there.txt", "two"),
        ("/Letter.txt", "without the app"),
        ("/New folder/A.txt", "a"),
        ("/New folder/New name.txt", "one"),
        ("/New there.txt", "new there"),
        ("/New.txt", "new"),
        ("/Renamed folder/Inside.txt", "inside"),
        ("/Same.txt", "two"),
    ]
    .into_iter()
    .map(|(path, text)| (path.to_owned(), text.to_owned()))
    .collect();
    let start = Instant::now();
    while windows.texts() != expected {
        assert!(start.elapsed() < Duration::from_secs(40), "{:#?}", windows.texts());
        thread::sleep(Duration::from_millis(50));
    }
    println!("    the server has everything: {:.1} s", start.elapsed().as_secs_f64());
    soon("the folder is the same", 40, || {
        expected.iter().all(|(path, text)| windows.reads(path, text)) && windows.names("").len() == 7
    });
}

#[test]
fn big_files_come_and_go() {
    let windows = Windows::new(TestServer::local().unwrap());
    let start = Instant::now();
    assert_eq!(fs::read_dir(windows.at(MANY)).unwrap().count(), MANY_COUNT);
    println!("    {MANY_COUNT} files: {} ms", start.elapsed().as_millis());

    let (film, odd) = (windows.at(BIG), windows.at(ODD));
    assert_eq!(space(&film), 0);
    let (mut piece, mut expected) = (vec![0; 1 << 20], vec![0; 1 << 20]);
    let (start, mut file, mut at) = (Instant::now(), File::open(&film).unwrap(), 0);
    loop {
        let count = file.read(&mut piece).unwrap();
        if count == 0 {
            break;
        }
        content::fill(BIG, at, &mut expected[..count]);
        assert!(piece[..count] == expected[..count], "wrong at {at}");
        at += count as u64;
    }
    assert_eq!(at, BIG_SIZE);
    println!("    1 GB: {:.1} s", start.elapsed().as_secs_f64());
    drop(file);
    thread::sleep(Duration::from_secs(1));
    assert!(space(&film) >= BIG_SIZE);

    // As Explorer does it, when somebody wants to have the space or the file.
    attrib(&["-P", "+U"], &film);
    soon("the space is free", 30, || space(&film) == 0);
    assert_eq!(space(&odd), 0);
    attrib(&["-U", "+P"], &odd);
    soon("a kept file is here", 30, || space(&odd) > 0);
    attrib(&["-U", "+P"], &windows.at("Notes"));
    windows.server.control.fall_silent();
    assert!(!fs::read(&odd).unwrap().is_empty());
    let start = Instant::now();
    let answer = File::open(&film).and_then(|file| file.seek_read(&mut piece, 0));
    println!("    without the server: {answer:?} after {:.1} s", start.elapsed().as_secs_f64());
    assert!(answer.is_err() && start.elapsed() < Duration::from_secs(60));
    windows.server.control.come_back();
}

#[test]
fn a_name_that_exists_twice_for_windows_is_not_lost() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "big");
    server.control.write("/letter.txt", "small");
    server.control.write("/What?.txt", "why");
    let mut windows = Windows::new(server);
    let all = windows.names("");
    assert_eq!(all.len(), 1, "{all:?}");
    let shown = all.into_iter().next().unwrap();
    thread::sleep(Duration::from_secs(2));
    windows.stop();
    fs::remove_file(windows.at(&shown)).unwrap();
    windows.start();
    soon("the one that was there is deleted", 20, || !windows.texts().contains_key(&format!("/{shown}")));
    soon("the other one appears", 20, || windows.names("").len() == 1);
    assert_ne!(windows.names(""), [shown]);
    assert_eq!(windows.texts().len(), 2, "{:?}", windows.texts());
}

#[test]
fn many_new_files_arrive() {
    const COUNT: usize = 600;
    let server = TestServer::empty().unwrap();
    for folder in ["/Old", "/Old/Deep", "/Old/Deep/Deeper"] {
        server.control.create_folder(folder);
        server.control.write(&format!("{folder}/Letter.txt"), "one");
    }
    let windows = Windows::new(server);
    assert_eq!(windows.names(""), ["Old"]);
    thread::sleep(Duration::from_secs(1));
    let listed = windows.server.control.listed();
    fs::create_dir(windows.at("New")).unwrap();
    // So many at once, and with such long names, that Windows loses count and only says that something has happened.
    let name = "A file with a long name ".repeat(6);
    thread::scope(|scope| {
        for first in 0..4 {
            let (windows, name) = (&windows, &name);
            scope.spawn(move || {
                for number in (first..COUNT).step_by(4) {
                    fs::write(windows.at(&format!("New/{name}{number}.txt")), number.to_string()).unwrap();
                }
            });
        }
    });
    soon("all of them are on the server", 100, || {
        windows.texts().keys().filter(|path| path.starts_with("/New/")).count() == COUNT
    });
    println!("    folders listed in the meantime: {}", windows.server.control.listed() - listed);
    for (path, text) in windows.texts().iter().filter(|(path, _)| path.starts_with("/New/")) {
        assert!(path.ends_with(&format!(" {text}.txt")), "{path}: {text}");
    }
    windows.has("Old/Deep/Deeper/Letter.txt", "one");
}

#[test]
fn windows_frees_no_space_before_a_change_is_safe() {
    let server = TestServer::empty().unwrap();
    for number in 0..5 {
        server.control.write(&format!("/Letter {number}.txt"), "one");
    }
    let windows = Windows::new(server);
    // What Windows does by itself when the disk is full, at once after a program has added something.
    let script = r#"
        Add-Type -Name Cloud -Namespace Win -MemberDefinition '[DllImport("cldapi.dll")]
            public static extern int CfDehydratePlaceholder(IntPtr file, long start, long size, int how, IntPtr later);'
        foreach ($number in 0..4) {
            $path = Join-Path $env:FOLDER "Letter $number.txt"
            [IO.File]::ReadAllText($path) | Out-Null
            [IO.File]::AppendAllText($path, " and more")
            $file = [IO.File]::Open($path, "Open", "ReadWrite", "None")
            "{0:x}" -f [Win.Cloud]::CfDehydratePlaceholder($file.SafeFileHandle.DangerousGetHandle(), 0, -1, 0, 0)
            $file.Close()
        }"#;
    let mut powershell = Command::new("powershell");
    let output = powershell.args(["-NoProfile", "-Command", script]).env("FOLDER", &windows.folder).output().unwrap();
    println!("    {output:?}");
    assert!(output.status.success());
    for number in 0..5 {
        let name = format!("Letter {number}.txt");
        windows.has(&name, "one and more");
        soon("the whole file is on the server", 20, || windows.there(&format!("/{name}"), "one and more"));
    }
}

#[test]
fn a_folder_is_kept_with_everything_in_it() {
    let server = TestServer::empty().unwrap();
    for folder in ["/Work", "/Work/Deep"] {
        server.control.create_folder(folder);
        server.control.write(&format!("{folder}/Letter.txt"), folder);
    }
    let windows = Windows::new(server);
    assert_eq!(windows.names(""), ["Work"]);
    attrib(&["+P"], &windows.at("Work"));
    let asked = |path| !windows.server.control.asked(path).is_empty();
    soon("everything is fetched", 40, || asked("/Work/Letter.txt") && asked("/Work/Deep/Letter.txt"));
    thread::sleep(Duration::from_secs(1));
    windows.server.control.fall_silent();
    windows.has("Work/Letter.txt", "/Work");
    windows.has("Work/Deep/Letter.txt", "/Work/Deep");
    windows.server.control.come_back();
    // What comes later belongs to it as well.
    windows.server.control.write("/Work/Deep/New.txt", "new");
    soon("a new file is fetched, too", 60, || asked("/Work/Deep/New.txt"));
    attrib(&["-P", "+U"], &windows.at("Work/Letter.txt"));
    soon("one of them makes room", 20, || space(&windows.at("Work/Letter.txt")) == 0);
    windows.has("Work/Letter.txt", "/Work");
}

#[test]
fn a_big_file_goes_to_the_server() {
    let windows = Windows::new(TestServer::empty().unwrap());
    let (start, mut piece) = (Instant::now(), vec![0; 1 << 20]);
    let mut file = File::create(windows.at("Film.mov")).unwrap();
    for number in 0..256_u64 {
        content::fill(BIG, number << 20, &mut piece);
        file.write_all(&piece).unwrap();
    }
    drop(file);
    println!("    256 MB written: {} ms", start.elapsed().as_millis());
    soon("256 MB are on the server", 60, || windows.server.control.all().contains_key("/Film.mov"));
    let content = windows.server.control.read("/Film.mov").unwrap();
    assert!(content.len() == 256 << 20 && content.ends_with(&piece));
}

#[test]
fn an_upload_survives_a_crash() {
    let mut windows = Windows::new(TestServer::empty().unwrap());
    const MEGABYTES: u64 = 192;
    // At different moments: while Mountli takes the file over, before the upload, in the middle of it, and afterwards.
    for (round, wait) in [150_u64, 700, 2_000, 2_300, 2_700, 4_000].into_iter().enumerate() {
        let (first, mut content) = (round as u64 * 7, vec![0; (MEGABYTES << 20) as usize]);
        content::fill(BIG, first << 20, &mut content);
        fs::write(windows.at("Film.mov"), &content).unwrap();
        thread::sleep(Duration::from_millis(wait));
        windows.stop();
        let arrived = windows.server.control.read("/Film.mov").is_some_and(|found| found == content);
        windows.start();
        println!("    round {round}: killed after {wait} ms, arrived before: {arrived}");
        soon("the whole file is on the server", 60, || {
            windows.server.control.read("/Film.mov").is_some_and(|found| found == content)
        });
        assert_eq!(windows.server.control.all().len(), 1, "{:?}", windows.server.control.all().keys());
        assert_eq!(windows.names(""), ["Film.mov"]);
        assert!(fs::read(windows.at("Film.mov")).unwrap() == content);
    }
}

#[test]
fn everything_can_be_kept_here() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    for path in ["/Letter.txt", "/Work/Plan.txt"] {
        server.control.write(path, path);
    }
    let windows = Windows::with(server, &["--everything"]);
    let asked = |path| !windows.server.control.asked(path).is_empty();
    // Nobody has looked into any folder yet.
    soon("everything is fetched", 40, || asked("/Letter.txt") && asked("/Work/Plan.txt"));
    thread::sleep(Duration::from_secs(1));
    windows.server.control.fall_silent();
    windows.has("Letter.txt", "/Letter.txt");
    windows.has("Work/Plan.txt", "/Work/Plan.txt");
    windows.server.control.come_back();
    windows.server.control.write("/Work/New.txt", "new");
    soon("a new file is fetched, too", 60, || asked("/Work/New.txt"));
}

#[test]
fn names_that_a_person_has_excluded_stay_here() {
    let server = TestServer::empty().unwrap();
    server.control.write("/old.iso", "one");
    let windows = Windows::with(server, &["--never", "node_modules", "--never", "*.iso"]);
    fs::create_dir(windows.at("node_modules")).unwrap();
    fs::write(windows.at("node_modules/a.js"), "a").unwrap();
    fs::write(windows.at("Linux.iso"), "new").unwrap();
    fs::write(windows.at("old.iso"), "two").unwrap();
    fs::write(windows.at("Letter.txt"), "letter").unwrap();
    soon("what the server has already goes on as before", 30, || windows.there("/old.iso", "two"));
    soon("so does everything else", 30, || windows.there("/Letter.txt", "letter"));
    thread::sleep(Duration::from_secs(3));
    assert_eq!(windows.texts().len(), 2, "{:?}", windows.texts());
    windows.has("node_modules/a.js", "a");
    windows.has("Linux.iso", "new");
    // With another name it goes on its way.
    fs::rename(windows.at("Linux.iso"), windows.at("Linux.txt")).unwrap();
    soon("a file with a new name is sent", 30, || windows.there("/Linux.txt", "new"));
}

#[test]
fn a_location_that_is_read_only_stays_as_it_is() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "one");
    server.control.create_folder("/Folder");
    server.control.write("/Folder/Other.txt", "other");
    let windows = Windows::with(server, &["--read-only"]);
    windows.has("Letter.txt", "one");
    windows.has("Folder/Other.txt", "other");
    let letter = windows.at("Letter.txt");
    let answers = [
        ("write", fs::write(&letter, "two")),
        ("append", File::options().append(true).open(&letter).map(drop)),
        ("delete", fs::remove_file(&letter)),
        ("rename", fs::rename(&letter, windows.at("Other.txt"))),
        ("move away", fs::rename(&letter, windows.data.path().join("Letter.txt"))),
        ("delete a folder", fs::remove_dir_all(windows.at("Folder"))),
        ("create a file", fs::write(windows.at("New.txt"), "new")),
        ("create a folder", fs::create_dir(windows.at("New folder"))),
        ("create a file in a folder", fs::write(windows.at("Folder/New.txt"), "new")),
    ];
    for (what, answer) in &answers {
        println!("    {what}: {answer:?}");
    }
    thread::sleep(Duration::from_secs(4));
    assert!(windows.server.control.changed().is_empty(), "{:?}", windows.server.control.changed());
    windows.has("Letter.txt", "one");
    windows.has("Folder/Other.txt", "other");
    // "Access to the cloud file is denied." This is what a cloud program can say when something should be deleted.
    const ERROR_CLOUD_FILE_ACCESS_DENIED: i32 = 395;
    for (what, answer) in answers {
        let error = answer.expect_err(what);
        let denied = error.kind() == ErrorKind::PermissionDenied;
        assert!(denied || error.raw_os_error() == Some(ERROR_CLOUD_FILE_ACCESS_DENIED), "{what}: {error:?}");
    }
    // What others change still arrives.
    windows.server.control.write("/Letter.txt", "two");
    soon("a change arrives", 45, || windows.reads("Letter.txt", "two"));
}

#[test]
fn what_leaves_the_folder_keeps_its_content() {
    let server = TestServer::empty().unwrap();
    for name in ["Read", "Unread", "Back"] {
        server.control.write(&format!("/{name}.txt"), name);
    }
    let windows = Windows::new(server);
    windows.has("Read.txt", "Read");
    windows.has("Back.txt", "Back");
    let outside = |name: &str| windows.data.path().join(name);
    for name in ["Read.txt", "Unread.txt", "Back.txt"] {
        let moved = fs::rename(windows.at(name), outside(name));
        println!("    {name} moves out: {moved:?}");
    }
    assert_eq!(fs::read_to_string(outside("Read.txt")).unwrap(), "Read");
    soon("they are deleted on the server", 20, || windows.texts().is_empty());
    let unread = fs::read_to_string(outside("Unread.txt"));
    println!("    the one that nobody has read: {unread:?}");
    assert_eq!(unread.unwrap(), "Unread");
    fs::rename(outside("Back.txt"), windows.at("Back.txt")).unwrap();
    soon("one comes back", 20, || windows.there("/Back.txt", "Back"));
    windows.has("Back.txt", "Back");
}

#[test]
fn a_file_in_use_waits() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "one");
    let windows = Windows::new(server);
    windows.has("Letter.txt", "one");
    // As long as somebody reads, nobody may take the old content away.
    const SHARE_READ: u32 = 1;
    let open = File::options().read(true).share_mode(SHARE_READ).open(windows.at("Letter.txt")).unwrap();
    windows.server.control.write("/Letter.txt", "from elsewhere");
    thread::sleep(Duration::from_secs(8));
    let mut text = [0; 3];
    open.seek_read(&mut text, 0).unwrap();
    assert_eq!(&text, b"one");
    drop(open);
    soon("the new version is there afterwards", 45, || windows.reads("Letter.txt", "from elsewhere"));
}

#[test]
fn a_removed_location_leaves_nothing_behind() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "one");
    server.control.create_folder("/Folder");
    server.control.write("/Folder/Other.txt", "other");
    let mut windows = Windows::new(server);
    windows.has("Letter.txt", "one");
    windows.has("Folder/Other.txt", "other");
    windows.stop();
    let removed = mountli(windows.data.path()).args(["remove", NAME]).output().unwrap();
    assert!(removed.status.success(), "{}", String::from_utf8_lossy(&removed.stderr));
    // The program that shows the folders cleans up.
    let mut program = mountli(windows.data.path()).arg("run").stdout(Stdio::piped()).spawn().unwrap();
    let first = BufReader::new(program.stdout.take().unwrap()).lines().next().unwrap().unwrap();
    windows.program = Some(program);
    assert!(first.starts_with("0 folders are there"), "{first}");
    assert!(!windows.folder.exists(), "{:?}", windows.names(""));
    assert_eq!(windows.texts().len(), 2);
}
/// Invents the same things again for the same seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, sides: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 20) as usize % sides
    }

    fn one<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.roll(all.len())]
    }
}

/// Everything in the folder with its text.
fn inside(folder: &Path) -> std::io::Result<BTreeMap<String, String>> {
    let (mut texts, mut folders) = (BTreeMap::new(), vec![(folder.to_owned(), String::new())]);
    while let Some((folder, above)) = folders.pop() {
        for entry in fs::read_dir(folder)? {
            let entry = entry?;
            let path = format!("{above}/{}", entry.file_name().to_string_lossy());
            if entry.file_type()?.is_dir() {
                folders.push((entry.path(), path));
            } else {
                texts.insert(path, fs::read_to_string(entry.path())?);
            }
        }
    }
    Ok(texts)
}

/// Two sides change the same few files at random, and Mountli crashes now and then. In the end both sides are the same,
/// and nothing is lost that nobody has replaced or deleted.
#[test]
fn whatever_happens_nothing_is_lost() {
    const FOLDERS: [&str; 3] = ["", "/One", "/Two"];
    const NAMES: [&str; 4] = ["A.txt", "B.txt", "C.txt", "D.txt"];
    let seed = std::env::var("SEED").ok().and_then(|seed| seed.parse().ok());
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos() as u64;
    let seed = seed.unwrap_or_else(now) | 1;
    println!("    seed {seed}");
    let mut dice = Dice(seed);
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/One");
    server.control.create_folder("/Two");
    let mut windows = Windows::new(server);
    // Each text exists once, so it says where it comes from.
    let mut alive = std::collections::BTreeSet::new();
    let mut story = Vec::new();
    for number in 0..90 {
        let path = |dice: &mut Dice| format!("{}/{}", dice.one(&FOLDERS), dice.one(&NAMES));
        let (from, to) = (path(&mut dice), path(&mut dice));
        let (here, there) = (windows.at(&from), windows.at(&to));
        let before = fs::read_to_string(&here);
        let control = &windows.server.control;
        let text = |path: &str| control.read(path).map(|text| String::from_utf8(text.to_vec()).unwrap());
        let what = dice.roll(20);
        let done = match what {
            0..5 => {
                let new = format!("here {number}");
                let may = before.is_ok() || !here.exists();
                let answer = if may { fs::write(&here, &new) } else { Ok(()) };
                if may && answer.is_ok() {
                    alive.retain(|text| Some(text) != before.as_ref().ok());
                    alive.insert(new);
                }
                format!("write {from}: {may} {answer:?}")
            }
            5..7 => {
                let answer = match &before {
                    Ok(_) => File::options().append(true).open(&here).and_then(|mut file| file.write_all(b", more")),
                    Err(_) => Ok(()),
                };
                if let (Ok(before), Ok(())) = (&before, &answer) {
                    alive.remove(before);
                    alive.insert(format!("{before}, more"));
                }
                format!("append {from}: {} {answer:?}", before.is_ok())
            }
            7..9 => {
                // As many programs save.
                let new = format!("saved {number}");
                let next = windows.at(&format!("{from}.new"));
                let may = before.is_ok();
                let answer = if may { fs::write(&next, &new).and_then(|()| fs::rename(&next, &here)) } else { Ok(()) };
                if may {
                    if answer.is_ok() {
                        alive.retain(|text| Some(text) != before.as_ref().ok());
                    }
                    alive.insert(new);
                }
                format!("save {from}: {may} {answer:?}")
            }
            9..11 => {
                let target = fs::read_to_string(&there);
                let may = before.is_ok() && from != to && (target.is_ok() || !there.exists());
                let answer = if may { fs::rename(&here, &there) } else { Ok(()) };
                if may && answer.is_ok() {
                    alive.retain(|text| Some(text) != target.as_ref().ok());
                }
                format!("rename {from} to {to}: {may} {answer:?}")
            }
            11..13 => {
                let answer = if before.is_ok() { fs::remove_file(&here) } else { Ok(()) };
                if let (Ok(before), Ok(())) = (&before, &answer) {
                    alive.remove(before);
                }
                format!("delete {from}: {} {answer:?}", before.is_ok())
            }
            13..16 => {
                let new = format!("there {number}");
                let old = text(&from);
                alive.retain(|text| Some(text) != old.as_ref());
                control.write(&from, new.clone());
                alive.insert(new);
                format!("the server writes {from}")
            }
            16 => {
                let old = text(&from);
                alive.retain(|text| Some(text) != old.as_ref());
                control.remove(&from);
                format!("the server deletes {from}")
            }
            17 => {
                if from != to && text(&from).is_some() {
                    let old = text(&to);
                    alive.retain(|text| Some(text) != old.as_ref());
                    control.rename(&from, &to);
                }
                format!("the server renames {from} to {to}")
            }
            _ => {
                if windows.program.is_some() {
                    windows.stop();
                    "crash".to_owned()
                } else {
                    windows.start();
                    "start".to_owned()
                }
            }
        };
        // The same clock as in the log, to find the two next to each other.
        let (now, requests) = (now() / 1_000_000, windows.server.control.changed().len());
        let (minutes, seconds, millis) = (now / 60_000 % 60, now / 1000 % 60, now % 1000);
        story.push(format!("{number} ({minutes:02}:{seconds:02}.{millis:03}, {requests} requests): {done}"));
        // Sometimes everything at once, sometimes with a pause in which something can arrive.
        let pause = [0, 0, 50, 300, 1_500, 3_000][dice.roll(6)];
        thread::sleep(Duration::from_millis(pause));
    }
    if windows.program.is_none() {
        windows.start();
    }
    // Both sides look again for a while after everything is the same for the first time.
    let (start, mut same) = (Instant::now(), None);
    loop {
        let (here, there) = (inside(&windows.folder), windows.texts());
        let lost: Vec<_> = alive.iter().filter(|text| !there.values().any(|found| found == *text)).collect();
        if here.as_ref().is_ok_and(|here| *here == there) && lost.is_empty() {
            let since = *same.get_or_insert_with(Instant::now);
            if since.elapsed() > Duration::from_secs(5) {
                break;
            }
        } else {
            same = None;
        }
        if start.elapsed() > Duration::from_secs(100) {
            println!("{}\n{:#?}", story.join("\n"), windows.server.control.changed());
            panic!("seed {seed}: lost {lost:?}\nhere: {here:#?}\nthere: {there:#?}");
        }
        thread::sleep(Duration::from_millis(200));
    }
    println!("    the same after {:.1} s, {} files", start.elapsed().as_secs_f64(), windows.texts().len());
}
