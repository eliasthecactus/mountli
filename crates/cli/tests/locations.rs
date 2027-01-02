//! Locations on the command line, from adding one to removing it, with the real program.
#![allow(clippy::unwrap_used)]

use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Command, Output, Stdio},
};

use mountli_testserver::TestServer;

fn mountli(dir: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mountli"));
    command
        .env("MOUNTLI_DIR", dir.join("data"))
        .env("MOUNTLI_KEY_FILE", dir.join("vault.key"))
        .env("MOUNTLI_FOLDERS", dir.join("folders"))
        .env("MOUNTLI_PASSWORD", "secret");
    command
}

fn run(dir: &Path, arguments: &[&str]) -> Output {
    mountli(dir).args(arguments).output().unwrap()
}

#[test]
fn a_location_is_added_shown_and_removed() {
    let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
    let address = format!("address={}", server.address());
    let added = run(dir.path(), &["add", "Cloud", "webdav", &address]);
    assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));

    let status = run(dir.path(), &["status"]);
    let text = String::from_utf8(status.stdout).unwrap();
    assert_eq!(text, "Cloud  everything is on the server\n");
    let status = run(dir.path(), &["status", "--json"]);
    assert!(!String::from_utf8(status.stdout).unwrap().contains("secret"));

    assert!(!run(dir.path(), &["remove", "Other"]).status.success());
    assert!(run(dir.path(), &["remove", "Cloud"]).status.success());
    assert_eq!(run(dir.path(), &["status"]).stdout, b"No locations yet.\n");
}

#[test]
fn locations_move_to_another_computer() {
    let server = TestServer::empty().unwrap();
    let (first, second) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let address = format!("address={}", server.address());
    let added = run(first.path(), &["add", "Cloud", "webdav", &address, "--never", "node_modules", "--never", "*.iso"]);
    assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));
    let file = first.path().join("moving.json");
    let with_password = |dir: &Path, password: &str, arguments: &[&str]| {
        mountli(dir).env("MOUNTLI_FILE_PASSWORD", password).args(arguments).arg(&file).output().unwrap()
    };
    let wrote = with_password(first.path(), "correct horse", &["export", "--logins"]);
    assert!(wrote.status.success(), "{}", String::from_utf8_lossy(&wrote.stderr));
    // Nothing that is there already is written over.
    assert!(!with_password(first.path(), "correct horse", &["export"]).status.success());
    assert!(!std::fs::read_to_string(&file).unwrap().contains("secret"));

    assert!(!with_password(second.path(), "wrong password", &["import"]).status.success());
    let text = |output: Output| String::from_utf8(output.stdout).unwrap();
    assert_eq!(text(with_password(second.path(), "correct horse", &["import"])), "1 locations are new here.\n");
    assert_eq!(text(with_password(second.path(), "correct horse", &["import"])), "0 locations are new here.\n");
    let status = text(run(second.path(), &["status", "--json"]));
    assert!(status.contains("node_modules") && status.contains("*.iso"), "{status}");
}

#[test]
fn an_encrypted_folder_is_created_and_opened() {
    let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
    let address = format!("address={}", server.address());
    let add = |name: &str, password: &str, how: &[&str]| {
        let mut command = mountli(dir.path());
        command.args(["add", name, "webdav", &address]).args(how).env("MOUNTLI_VAULT_PASSWORD", password);
        command.output().unwrap()
    };
    // An empty folder is only encrypted if somebody says so.
    assert!(!add("Secret", "a public password", &["--vault", "open"]).status.success());
    assert!(server.control.all().is_empty());
    let added = add("Secret", "a public password", &["--vault", "create"]);
    assert!(added.status.success(), "{}", String::from_utf8_lossy(&added.stderr));
    assert!(server.control.read("/vault.cryptomator").is_some());
    let wrong = add("Again", "another password", &["--vault", "open"]);
    assert!(String::from_utf8_lossy(&wrong.stderr).contains("password of the encrypted folder is wrong"));
    assert!(add("Again", "a public password", &["--vault", "open"]).status.success());
    let status = String::from_utf8(run(dir.path(), &["status", "--json"]).stdout).unwrap();
    assert!(status.contains("Secret") && status.contains("Again") && !status.contains("public password"));
}

#[test]
fn a_folder_in_the_format_of_rclone_is_created_and_opened() {
    let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
    let address = format!("address={}", server.address());
    let add = |name: &str, passwords: [&str; 2], how: &[&str]| {
        let mut command = mountli(dir.path());
        command.args(["add", name, "webdav", &address, "vault=rclone"]).args(how);
        command.env("MOUNTLI_VAULT_PASSWORD", passwords[0]).env("MOUNTLI_VAULT_SALT", passwords[1]);
        command.output().unwrap()
    };
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    let right = ["a public password", "a second one"];
    // Nothing in an empty folder can tell whether the passwords are right, so somebody has to say that it is a new one.
    let empty = add("Secret", right, &[]);
    assert!(text(&empty.stderr).contains("no encrypted folder here"), "{}", text(&empty.stderr));
    let added = add("Secret", right, &["--vault", "create"]);
    assert!(added.status.success(), "{}", text(&added.stderr));
    assert!(server.control.all().is_empty());

    // From `rclone cryptdecode --reverse`, with the same two passwords.
    server.control.create_folder("/nqb13e6sf9g6sl7rvd2ftiv5o8");
    for (name, passwords) in [("One", ["a public password", ""]), ("Two", ["another password", "a second one"])] {
        let wrong = add(name, passwords, &["--vault", "open"]);
        assert!(text(&wrong.stderr).contains("password of the encrypted folder is wrong"), "{}", text(&wrong.stderr));
    }
    assert!(add("Again", right, &[]).status.success());
    let again = add("Once more", right, &["--vault", "create"]);
    assert!(again.status.success(), "what is there already is opened: {}", text(&again.stderr));
    let status = text(&run(dir.path(), &["status", "--json"]).stdout);
    assert!(status.contains("Again") && !status.contains("public password") && !status.contains("a second one"));
}

#[test]
fn a_location_that_does_not_work_is_not_added() {
    let dir = tempfile::tempdir().unwrap();
    for options in [&["webdav", "address=http://127.0.0.1:9"][..], &["sftp"], &["floppy"], &["webdav", "address"]] {
        let answer = run(dir.path(), &[&["add", "Cloud"], options].concat());
        assert!(!answer.status.success() && !answer.stderr.is_empty(), "{options:?}");
    }
    assert_eq!(run(dir.path(), &["status"]).stdout, b"No locations yet.\n");
}

#[test]
fn a_nextcloud_is_added_without_a_password() {
    let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
    let address = format!("address={}", server.address());
    let arguments = ["add", "Cloud", "webdav", &address, "--browser"];
    let mut program = mountli(dir.path()).args(arguments).stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(program.stdout.take().unwrap()).lines().map(Result::unwrap);
    let page = lines.find(|line| line.contains("http")).unwrap();
    server.control.confirm(page.trim());
    assert!(program.wait().unwrap().success());
    assert_eq!(server.control.passwords(), 1);
    assert_eq!(run(dir.path(), &["status"]).stdout, b"Cloud  everything is on the server\n");
}

#[cfg(target_os = "linux")]
#[test]
fn run_shows_every_location_and_cleans_up_when_it_is_stopped() {
    use std::{fs, thread, time::Duration};

    let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
    server.control.write("/Letter.txt", "hello");
    let address = format!("address={}", server.address());
    assert!(run(dir.path(), &["add", "Cloud", "webdav", &address]).status.success());
    assert!(run(dir.path(), &["add", "Archive", "webdav", &address, "--read-only"]).status.success());

    let mut program = mountli(dir.path()).arg("run").stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(program.stdout.take().unwrap()).lines();
    assert!(lines.any(|line| line.unwrap().starts_with("2 folders")));
    let folders = dir.path().join("folders");
    assert_eq!(fs::read(folders.join("Cloud/Letter.txt")).unwrap(), b"hello");
    assert_eq!(fs::read(folders.join("Archive/Letter.txt")).unwrap(), b"hello");
    assert!(fs::write(folders.join("Archive/New.txt"), "no").is_err());
    fs::write(folders.join("Cloud/New.txt"), "yes").unwrap();

    // As a service is stopped, right after a change.
    assert!(Command::new("kill").arg(program.id().to_string()).status().unwrap().success());
    assert!(program.wait().unwrap().success());
    assert_eq!(fs::read_dir(&folders).unwrap().count(), 0, "no folder stays behind");
    let program = mountli(dir.path()).arg("run").stdout(Stdio::null()).spawn();
    let mut program = program.unwrap();
    for _ in 0..200 {
        if server.control.read("/New.txt").is_some() {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(server.control.read("/New.txt").unwrap(), "yes");
    assert!(Command::new("kill").arg(program.id().to_string()).status().unwrap().success());
    program.wait().unwrap();
}
