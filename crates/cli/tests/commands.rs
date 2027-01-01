//! Runs the real program.

use std::{
    io::{BufRead, BufReader, Write},
    process::{Command, Output, Stdio},
};

fn mountli() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_mountli"));
    command.env_remove("MOUNTLI_DIR");
    command
}

fn text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn a_new_device_has_nothing_to_show() {
    let dir = tempfile::tempdir().unwrap();
    let output = mountli().args(["status", "--dir"]).arg(dir.path()).output().unwrap();
    assert!(output.status.success());
    assert_eq!(text(&output), "No locations yet.\n");
}

#[test]
fn status_lists_every_location() {
    let output = mountli().args(["status", "--examples"]).output().unwrap();
    let expected = "\
Nextcloud       2 changes on the way to the server
NAS at home     1 file changed in two places
Backups         everything is on the server
Old web server  not reachable, 1 change waiting
";
    assert_eq!(text(&output), expected);
}

#[test]
fn status_speaks_json() {
    let output = mountli().args(["status", "--examples", "--json"]).output().unwrap();
    let locations: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(locations[1]["name"], "NAS at home");
}

#[test]
fn a_second_process_is_told_why_it_has_to_wait() {
    let dir = tempfile::tempdir().unwrap();
    let mut server =
        mountli().args(["serve", "--port", "0", "--dir"]).arg(dir.path()).stdout(Stdio::piped()).spawn().unwrap();
    let mut lines = BufReader::new(server.stdout.take().unwrap()).lines();
    let address = lines.find_map(|line| line.ok().filter(|line| line.contains("http://127.0.0.1:")));
    let output = mountli().args(["status", "--dir"]).arg(dir.path()).output().unwrap();
    server.kill().unwrap();
    server.wait().unwrap();
    assert!(address.is_some());
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("already running"));
}

#[test]
fn nothing_opens_for_other_devices_without_protection() {
    let dir = tempfile::tempdir().unwrap();
    let serve = |more: &[&str]| {
        let output = mountli().args(["serve", "--no-folders", "--dir"]).arg(dir.path()).args(more).output().unwrap();
        assert!(!output.status.success());
        String::from_utf8_lossy(&output.stderr).into_owned()
    };
    let address = ["--address", "https://files.example.ch"];
    assert!(serve(&["--listen", "0.0.0.0:0"]).contains("--address"));
    assert!(serve(&address).contains("mountli password"));

    let password = |given: &str| {
        let mut set = mountli();
        set.args(["password", "--dir"]).arg(dir.path()).stdin(Stdio::piped()).stderr(Stdio::null());
        let mut set = set.stdout(Stdio::null()).spawn().unwrap();
        set.stdin.take().unwrap().write_all(given.as_bytes()).unwrap();
        set.wait().unwrap().success()
    };
    assert!(!password("too short\n"));
    assert!(password("a long enough password\n"));
    assert!(serve(&[&address[..], &["--listen", "0.0.0.0:0"]].concat()).contains("without HTTPS"));
}
