//! One device and one server.
#![allow(clippy::unwrap_used)]

mod common;

use std::{
    env, fs, iter,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant, SystemTime},
};

use common::{device, device_on, device_with, encrypted, encrypted_at, on_server, on_storage, quick, storage, texts};
use mountli_files::{Answer, Change, Choice, DEEPEST, Files, Link, Never, Options, State, Wish};
use mountli_storage::{AWAY, Error, Provider, Secrets, Storage, Target};
use mountli_testserver::{
    Fault, TestServer,
    content::{self, BIG, BIG_SIZE},
};

#[tokio::test]
async fn everything_that_is_done_here_happens_on_the_server() {
    for direct in [false, true] {
        let server = TestServer::empty().unwrap();
        let device = device_with(&server, direct, quick());
        device.files.create_folder(Files::ROOT, "Plans").unwrap();
        device.write("/Plans/A & B 100%.txt", "a").await.unwrap();
        device.write("/Letter.txt", "one").await.unwrap();
        assert_eq!(device.read("/Letter.txt").await.unwrap(), "one");
        device.finish().await;
        assert_eq!(
            on_server(&server),
            texts(&[("/Letter.txt", "one"), ("/Plans/", ""), ("/Plans/A & B 100%.txt", "a")])
        );

        device.write("/Letter.txt", "second").await.unwrap();
        device.rename("/Plans", "/Old plans").await.unwrap();
        device.rename("/Letter.txt", "/Old plans/Letter.txt").await.unwrap();
        device.remove("/Old plans/A & B 100%.txt").await.unwrap();
        assert_eq!(device.names("/Old plans").await, ["Letter.txt"]);
        device.finish().await;
        assert_eq!(on_server(&server), texts(&[("/Old plans/", ""), ("/Old plans/Letter.txt", "second")]));
        device.remove("/Old plans").await.unwrap();
        device.finish().await;
        assert_eq!(on_server(&server), []);
        assert_eq!(device.files.status().unwrap().here, 0);
    }
}

#[tokio::test]
async fn waiting_ends_when_nothing_moves_and_not_before() {
    let server = TestServer::empty().unwrap();
    let device = device(&server);
    device.write("/Letter.txt", "one").await.unwrap();
    device.finish().await;
    server.control.fall_silent();
    device.write("/Letter.txt", "second").await.unwrap();
    let start = Instant::now();
    let still = Duration::from_secs(2);
    assert!(matches!(device.files.finish(still).await, Err(Error::Unreachable(_))));
    assert!(start.elapsed() >= still && start.elapsed() < Duration::from_secs(30), "{:?}", start.elapsed());
    server.control.come_back();
    assert!(matches!(device.files.answer(Wish::Finish).await, Ok(Answer::Done)));
    assert_eq!(on_server(&server), texts(&[("/Letter.txt", "second")]));
}

#[tokio::test]
async fn a_folder_is_there_while_it_moves_on_the_server() {
    let server = TestServer::empty().unwrap();
    let device = device(&server);
    device.files.create_folder(Files::ROOT, "Plans").unwrap();
    device.write("/Plans/Letter.txt", "one").await.unwrap();
    device.write("/Plans/Note.txt", "two").await.unwrap();
    device.finish().await;
    server.control.fail([Fault::SlowMove]);
    device.rename("/Plans", "/Old plans").await.unwrap();
    while !server.control.all().contains_key("/Old plans") {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    // Nobody here knows yet that the server has done it, and the old folder looks empty.
    assert_eq!(device.names("/Old plans").await, ["Letter.txt", "Note.txt"]);
    device.remove("/Old plans/Note.txt").await.unwrap();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Old plans/", ""), ("/Old plans/Letter.txt", "one")]));
}

#[tokio::test]
async fn what_others_do_shows_up_here() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "one");
    let device = device(&server);
    assert_eq!(device.read("/Letter.txt").await.unwrap(), "one");
    let mut changes = device.files.changes();
    server.control.write("/Letter.txt", "second");
    server.control.create_folder("/New");
    server.control.write("/New/Deep.txt", "deep");
    assert_eq!(device.names("/").await, ["Letter.txt", "New"]);
    assert_eq!(device.read("/Letter.txt").await.unwrap(), "second");
    assert_eq!(device.read("/New/Deep.txt").await.unwrap(), "deep");
    assert!(matches!(changes.try_recv(), Ok(Change::Content { .. })));
    server.control.remove("/New");
    server.control.remove("/Letter.txt");
    assert_eq!(device.names("/").await, Vec::<String>::new());
}

#[tokio::test]
async fn a_second_look_needs_no_network() {
    let server = TestServer::local().unwrap();
    let device = device(&server);
    let item = device.files.at(BIG).await.unwrap();
    assert_eq!(item.state, State::Server);
    let handle = device.files.open_file(item.id, false).unwrap();
    let middle = BIG_SIZE / 2 + 5;
    let mut expected = vec![0; 700_000];
    content::fill(BIG, middle, &mut expected);
    for _ in 0..3 {
        assert_eq!(device.files.read(&handle, middle..middle + 700_000).await.unwrap(), expected);
    }
    assert_eq!(server.control.asked(BIG).len(), 1);
    assert_eq!(device.files.about(item.id).unwrap().state, State::Server);
    drop(handle);
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(device.files.about(item.id).unwrap().state, State::Partly);

    // Also after a restart, and without a server.
    let device = device.restart().await;
    device.names("/").await;
    server.control.fall_silent();
    let handle = device.files.open_file(device.files.at(BIG).await.unwrap().id, false).unwrap();
    let start = Instant::now();
    assert_eq!(device.files.read(&handle, middle..middle + 700_000).await.unwrap(), expected);
    assert!(start.elapsed() < Duration::from_secs(1));
    assert!(device.files.read(&handle, 0..10).await.is_err());
}

#[tokio::test]
async fn work_goes_on_without_a_network() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "one");
    let device = device(&server);
    device.read("/Letter.txt").await.unwrap();
    server.control.fall_silent();
    device.write("/Letter.txt", "changed on the train").await.unwrap();
    device.files.create_folder(Files::ROOT, "New").unwrap();
    device.write("/New/Note.txt", "a note").await.unwrap();
    assert_eq!(device.read("/New/Note.txt").await.unwrap(), "a note");
    let status = device.files.status().unwrap();
    assert_eq!((status.waiting_changes, status.waiting_bytes), (3, 26));
    let device = device.restart().await;
    assert_eq!(device.read("/Letter.txt").await.unwrap(), "changed on the train");
    server.control.come_back();
    device.finish().await;
    let wanted = [("/Letter.txt", "changed on the train"), ("/New/", ""), ("/New/Note.txt", "a note")];
    assert_eq!(on_server(&server), texts(&wanted));
}

/// With nothing to send and nobody who looks, somebody still has to find out that the server is back.
#[tokio::test]
async fn the_server_is_back_although_nobody_asks() {
    let server = TestServer::empty().unwrap();
    let device = device(&server);
    let link = || device.files.status().unwrap().link;
    server.control.fail(iter::repeat_n(Fault::Refused(503), 1000));
    let new = device.files.create_folder(Files::ROOT, "New").unwrap().id;
    while !matches!(link(), Link::Offline(_)) {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    device.files.remove(new, true).unwrap();
    assert_eq!(device.files.status().unwrap().waiting_changes, 0);
    server.control.fail_no_more();
    let start = Instant::now();
    while link() != Link::Online {
        assert!(start.elapsed() < Duration::from_secs(15), "{:?}", link());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[tokio::test]
async fn saving_as_programs_do_is_one_new_version() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/remote.php");
    server.control.create_folder("/remote.php/dav");
    server.control.write("/remote.php/dav/Letter.txt", "one");
    // On a busy computer, the steps of a program take longer.
    let device = device_with(&server, true, Options { quiet: Duration::from_millis(500), ..quick() });
    // Write next to it, then take its place.
    device.write("/Letter.txt.tmp", "second").await.unwrap();
    device.rename("/Letter.txt.tmp", "/Letter.txt").await.unwrap();
    device.finish().await;
    // Put the old one aside, write, delete the old one.
    device.rename("/Letter.txt", "/Letter.txt~").await.unwrap();
    device.write("/Letter.txt", "third").await.unwrap();
    device.remove("/Letter.txt~").await.unwrap();
    device.finish().await;
    // Delete and write again.
    device.remove("/Letter.txt").await.unwrap();
    device.write("/Letter.txt", "fourth").await.unwrap();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Letter.txt", "fourth")]));
    assert_eq!(server.control.changed(), ["PUT /remote.php/dav/Letter.txt"; 3]);
}

#[tokio::test]
async fn an_empty_file_is_a_file_too() {
    let server = TestServer::empty().unwrap();
    let device = device(&server);
    assert!(device.names("/").await.is_empty());
    tokio::time::sleep(Duration::from_millis(100)).await;
    drop(device.files.create_file(Files::ROOT, "Empty").unwrap());
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Empty", "")]));
}

#[tokio::test]
async fn names_can_be_swapped() {
    let server = TestServer::empty().unwrap();
    let device = device(&server);
    device.write("/A.txt", "a").await.unwrap();
    device.write("/B.txt", "b").await.unwrap();
    device.files.create_folder(Files::ROOT, "Outer").unwrap();
    let outer = device.files.at("/Outer").await.unwrap().id;
    device.files.create_folder(outer, "Inner").unwrap();
    device.finish().await;
    device.rename("/A.txt", "/C.txt").await.unwrap();
    device.rename("/B.txt", "/A.txt").await.unwrap();
    device.rename("/C.txt", "/B.txt").await.unwrap();
    device.rename("/Outer/Inner", "/Inner").await.unwrap();
    device.rename("/Outer", "/Inner/Outer").await.unwrap();
    device.finish().await;
    let wanted = [("/A.txt", "b"), ("/B.txt", "a"), ("/Inner/", ""), ("/Inner/Outer/", "")];
    assert_eq!(on_server(&server), texts(&wanted));
    assert_eq!(device.read("/A.txt").await.unwrap(), "b");
}

#[tokio::test]
async fn a_change_on_both_sides_keeps_both() {
    for direct in [false, true] {
        let server = TestServer::empty().unwrap();
        let (one, two) = (device_with(&server, direct, quick()), device_with(&server, direct, quick()));
        one.write("/Plan.dwg", "first").await.unwrap();
        one.finish().await;
        assert_eq!(two.read("/Plan.dwg").await.unwrap(), "first");
        let program = one.files.open_file(one.files.at("/Plan.dwg").await.unwrap().id, true).unwrap();
        one.files.write(&program, 0, b"from one!").await.unwrap();
        two.write("/Plan.dwg", "from two").await.unwrap();
        two.finish().await;
        drop(program);
        one.finish().await;
        let conflict = one.files.status().unwrap().conflicts.pop().unwrap();
        assert!(conflict.mine_path.starts_with("/Plan (from this device, "), "{conflict:?}");
        assert!(conflict.mine_path.ends_with(").dwg"), "{conflict:?}");
        assert_eq!(conflict.other_path, "/Plan.dwg");
        assert_eq!(one.read("/Plan.dwg").await.unwrap(), "from two");
        assert_eq!(one.read(&conflict.mine_path).await.unwrap(), "from one!");
        assert_eq!(two.names("/").await.len(), 2);

        one.files.decide(conflict.mine, Choice::Mine).unwrap();
        one.finish().await;
        assert_eq!(on_server(&server), texts(&[("/Plan.dwg", "from one!")]));
        assert!(one.files.status().unwrap().conflicts.is_empty());
    }
}

#[tokio::test]
async fn an_answer_that_got_lost_is_not_a_conflict() {
    for direct in [false, true] {
        let server = TestServer::empty().unwrap();
        let device = device_with(&server, direct, quick());
        device.write("/Letter.txt", "one").await.unwrap();
        device.finish().await;
        // With a file next to the old one, the second request is the one that counts.
        server.control.fail(if direct { vec![Fault::LostAnswer] } else { vec![Fault::None, Fault::LostAnswer] });
        device.write("/Letter.txt", "second").await.unwrap();
        device.finish().await;
        server.control.fail([Fault::LostAnswer]);
        device.rename("/Letter.txt", "/Renamed.txt").await.unwrap();
        device.finish().await;
        server.control.fail([Fault::LostAnswer]);
        device.files.create_folder(Files::ROOT, "New").unwrap();
        device.finish().await;
        device.names("/").await;
        device.finish().await;
        assert_eq!(on_server(&server), texts(&[("/New/", ""), ("/Renamed.txt", "second")]));
        server.control.fail([Fault::LostAnswer]);
        device.remove("/Renamed.txt").await.unwrap();
        device.finish().await;
        assert_eq!(on_server(&server), texts(&[("/New/", "")]));
        assert!(device.files.status().unwrap().conflicts.is_empty());
    }
}

#[tokio::test]
async fn a_change_is_worth_more_than_a_deletion() {
    let server = TestServer::empty().unwrap();
    let device = device(&server);
    device.files.create_folder(Files::ROOT, "Plans").unwrap();
    device.write("/Plans/A.txt", "a").await.unwrap();
    device.write("/Plans/B.txt", "b").await.unwrap();
    device.finish().await;
    // Changed here, and the whole folder is deleted there.
    server.control.fall_silent();
    device.write("/Plans/A.txt", "a, and more").await.unwrap();
    server.control.remove("/Plans");
    server.control.come_back();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Plans/", ""), ("/Plans/A.txt", "a, and more")]));
    // Deleted here, and changed there.
    device.names("/Plans").await;
    device.remove("/Plans").await.unwrap();
    server.control.write("/Plans/A.txt", "from somebody else");
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Plans/", ""), ("/Plans/A.txt", "from somebody else")]));
    assert_eq!(device.read("/Plans/A.txt").await.unwrap(), "from somebody else");
}

#[tokio::test]
async fn a_refused_deletion_keeps_no_other_waiting() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Keep");
    server.control.write("/Keep/Stays.txt", "x");
    server.control.write("/Keep/Goes.txt", "x");
    let device = device(&server);
    assert_eq!(device.names("/Keep").await.len(), 2);
    server.control.fail([Fault::Refused(403)]);
    device.remove("/Keep/Stays.txt").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let problems = device.files.status().unwrap().problems;
    assert_eq!(problems.iter().map(|(path, _)| path.as_str()).collect::<Vec<_>>(), ["/Keep/Stays.txt"]);
    device.remove("/Keep/Goes.txt").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(on_server(&server), texts(&[("/Keep/", ""), ("/Keep/Stays.txt", "x")]));
}

/// The inner folder takes the name of the outer one, which goes. The server does not let the outer one move.
#[tokio::test]
async fn a_folder_that_cannot_move_stops_nothing_else() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Photos");
    server.control.create_folder("/Photos/Photos");
    server.control.write("/Photos/Photos/Sea.jpg", "x");
    let device = device_with(&server, false, Options { quiet: Duration::from_millis(300), ..quick() });
    device.names("/Photos").await;
    assert_eq!(device.names("/Photos/Photos").await, ["Sea.jpg"]);
    server.control.fix("/Photos");
    device.rename("/Photos", "/Old").await.unwrap();
    device.rename("/Old/Photos", "/Photos").await.unwrap();
    device.remove("/Old").await.unwrap();
    device.write("/Letter.txt", "text").await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let tries = server.control.history().iter().filter(|line| line.starts_with("MOVE /Photos http")).count();
    assert!((1..5).contains(&tries), "{tries}");
    assert_eq!(server.control.read("/Letter.txt").as_deref(), Some(&b"text"[..]));
    assert_eq!(device.files.status().unwrap().problems.len(), 1);
    server.control.unfix();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Letter.txt", "text"), ("/Photos/", ""), ("/Photos/Sea.jpg", "x")]));
}

/// Where a folder cannot move, the old one has to be deleted before the new one gets its name.
#[tokio::test]
async fn a_new_folder_with_the_same_name_is_no_yes() {
    for yes in [true, false] {
        let server = TestServer::empty().unwrap();
        server.control.create_folder("/Many");
        for number in 0..60 {
            server.control.write(&format!("/Many/{number}.txt"), "x");
        }
        let device = device_with(&server, false, Options { quiet: Duration::from_millis(300), ..quick() });
        assert_eq!(device.names("/Many").await.len(), 60);
        server.control.fix("/Many");
        device.remove("/Many").await.unwrap();
        device.files.create_folder(Files::ROOT, "Many").unwrap();
        device.write("/Many/New.txt", "new").await.unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(server.control.all().len(), 61);
        assert_eq!(device.files.status().unwrap().asked_deletions, 61);
        if yes {
            device.files.agree_to_delete();
            device.finish().await;
            assert_eq!(on_server(&server), texts(&[("/Many/", ""), ("/Many/New.txt", "new")]));
        } else {
            // Both stay, and one of them gets another name.
            server.control.unfix();
            device.files.undo_delete().unwrap();
            // By itself, and not because the test asks for it.
            tokio::time::sleep(Duration::from_secs(2)).await;
            assert_eq!(server.control.all().len(), 63);
            assert_eq!(device.names("/").await.len(), 2);
        }
    }
}

#[tokio::test]
async fn many_deletions_need_a_yes() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Many");
    for number in 0..60 {
        server.control.write(&format!("/Many/{number}.txt"), "x");
    }
    let device = device(&server);
    assert_eq!(device.names("/Many").await.len(), 60);
    device.remove("/Many").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(server.control.all().len(), 61);
    assert_eq!(device.files.status().unwrap().asked_deletions, 61);
    device.files.undo_delete().unwrap();
    assert_eq!(device.names("/Many").await.len(), 60);
    device.remove("/Many").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    device.files.agree_to_delete();
    device.finish().await;
    assert_eq!(server.control.all().len(), 0);
    let changed = server.control.changed();
    assert!(changed[0] == "MOVE /Many" && changed[1].starts_with("DELETE /.mountli-away-") && changed.len() == 2);
    // The yes was for these, and not for what somebody deletes by mistake later.
    server.control.create_folder("/More");
    for number in 0..60 {
        server.control.write(&format!("/More/{number}.txt"), "x");
    }
    device.names("/").await;
    assert_eq!(device.names("/More").await.len(), 60);
    device.remove("/More").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(server.control.all().len(), 61);
    assert_eq!(device.files.status().unwrap().asked_deletions, 61);
}

#[tokio::test]
async fn a_folder_that_is_suddenly_empty_gets_a_second_look() {
    let server = TestServer::empty().unwrap();
    for number in 0..10 {
        server.control.write(&format!("/{number}.txt"), "x");
    }
    let device = device(&server);
    assert_eq!(device.names("/").await.len(), 10);
    // The disk of the server disappears, and comes back a moment later.
    for number in 0..10 {
        server.control.remove(&format!("/{number}.txt"));
    }
    let back = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        for number in 0..10 {
            server.control.write(&format!("/{number}.txt"), "x");
        }
    };
    let (names, ()) = tokio::join!(device.names("/"), back);
    assert_eq!(names.len(), 10);
}

#[tokio::test]
async fn a_full_server_is_named_and_tried_again() {
    let server = TestServer::empty().unwrap();
    let device = device(&server);
    server.control.fail([Fault::Refused(507)]);
    device.write("/Letter.txt", "one").await.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let status = device.files.status().unwrap();
    assert_eq!(status.problems, [("/Letter.txt".to_owned(), "The storage is full.".to_owned())]);
    assert_eq!((status.link, status.waiting_changes), (Link::Online, 1));
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Letter.txt", "one")]));
    assert!(device.files.status().unwrap().problems.is_empty());
}

#[tokio::test]
async fn a_file_is_sent_while_the_next_version_is_written() {
    let server = TestServer::empty().unwrap();
    let device = device(&server);
    let text = "a".repeat(30 << 20);
    let id = device.write("/Big.txt", &text).await.unwrap();
    let start = Instant::now();
    while device.files.about(id).unwrap().state != State::Sending {
        assert!(start.elapsed() < Duration::from_secs(10));
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    let handle = device.files.open_file(id, true).unwrap();
    device.files.write(&handle, 0, b"second").await.unwrap();
    drop(handle);
    device.finish().await;
    let found = device.read("/Big.txt").await.unwrap();
    assert!(found.starts_with("seconda") && found.len() == text.len());
    assert!(on_server(&server) == [("/Big.txt".to_owned(), found)]);
    assert!(device.files.status().unwrap().conflicts.is_empty());
}

#[tokio::test]
async fn everything_can_be_kept_here() {
    let server = TestServer::empty().unwrap();
    for folder in ["/Work", "/Work/Deep"] {
        server.control.create_folder(folder);
    }
    for name in ["/a.txt", "/Work/b.txt", "/Work/Deep/c.txt", "/Work/Outlook.pst", "/Work/Broken.iso"] {
        server.control.write(name, "text");
    }
    // Two of them cannot be read, and for one, the server has a problem of its own each time. The others come
    // nevertheless, and somebody hears about it.
    server.control.close("/Work/Outlook.pst");
    server.control.break_it("/Work/Broken.iso");
    let device = device(&server);
    device.files.keep(Files::ROOT, true).unwrap();
    let start = Instant::now();
    let here = async |path: &str| device.files.at(path).await.is_ok_and(|item| item.state == State::Both);
    for name in ["/a.txt", "/Work/b.txt", "/Work/Deep/c.txt"] {
        while !here(name).await {
            assert!(start.elapsed() < Duration::from_secs(40), "{name}");
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    assert!(device.files.stays(device.files.at("/Work/Deep/c.txt").await.unwrap().id).unwrap());
    while device.files.status().unwrap().missing.is_empty() {
        assert!(start.elapsed() < Duration::from_secs(60), "{:?}", device.files.status());
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let mut missing: Vec<String> = device.files.status().unwrap().missing.into_iter().map(|(path, _)| path).collect();
    missing.sort();
    assert_eq!(missing, ["/Work/Broken.iso", "/Work/Outlook.pst"]);
}

/// A folder of this computer with something in it that no list shows, such as the socket of a program.
#[cfg(unix)]
#[tokio::test]
async fn a_folder_with_something_hidden_comes_back() {
    let (server, disk) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
    std::fs::create_dir(disk.path().join("Old")).unwrap();
    std::fs::write(disk.path().join("Old/a.txt"), "one").unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(disk.path().join("Old/s")).unwrap();
    let target = Target::new(Provider::Local, &[("folder", disk.path().to_str().unwrap())]);
    let device = device_on(&server, Storage::new(&target, &Secrets::default()).unwrap(), quick());
    device.files.remove(device.files.at("/Old").await.unwrap().id, true).unwrap();
    device.finish().await;
    eventually(|| disk.path().join("Old/s").exists()).await;
    assert_eq!(std::fs::read_to_string(disk.path().join("Old/a.txt")).unwrap(), "one");
    assert_eq!(std::fs::read_dir(disk.path()).unwrap().count(), 1);
    assert!(device.files.at("/Old/a.txt").await.is_ok());
}

#[tokio::test]
async fn what_programs_write_for_themselves_stays_here() {
    let server = TestServer::empty().unwrap();
    let device = device(&server);
    let id = device.write("/.DS_Store", "x").await.unwrap();
    device.write("/.Letter.txt.swp", "x").await.unwrap();
    assert_eq!(device.files.about(id).unwrap().state, State::Here);
    device.write("/~$Letter.docx", "the letter").await.unwrap();
    device.rename("/~$Letter.docx", "/Letter.docx").await.unwrap();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Letter.docx", "the letter")]));
    assert_eq!(device.names("/").await, [".DS_Store", ".Letter.txt.swp", "Letter.docx"]);
}

async fn eventually(happens: impl Fn() -> bool) {
    let start = Instant::now();
    while !happens() {
        assert!(start.elapsed() < Duration::from_secs(20), "it never happens");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

#[tokio::test]
async fn content_waits_while_the_network_costs_money() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Photos");
    server.control.write("/Photos/kept.jpg", "picture");
    server.control.write("/read.txt", "text");
    let (network, costly) = tokio::sync::watch::channel(true);
    let device = device_with(&server, false, Options { costly: Some(costly), ..quick() });
    // What somebody asks for comes, and names cost next to nothing.
    assert_eq!(device.read("/read.txt").await.unwrap(), "text");
    device.files.create_folder(Files::ROOT, "New").unwrap();
    device.write("/New/big.bin", "content").await.unwrap();
    device.rename("/read.txt", "/New/read.txt").await.unwrap();
    let photos = device.files.at("/Photos").await.unwrap();
    device.files.keep(photos.id, true).unwrap();
    let waiting = async || tokio::time::timeout(Duration::from_secs(10), device.files.finished()).await.unwrap();
    assert!(matches!(waiting().await, Err(Error::Unreachable(_))));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let now = [("/New/", ""), ("/New/read.txt", "text"), ("/Photos/", ""), ("/Photos/kept.jpg", "picture")];
    assert_eq!(on_server(&server), texts(&now));
    let status = device.files.status().unwrap();
    assert_eq!((status.saving, status.waiting_changes, status.link), (true, 1, Link::Online));
    assert!(server.control.asked("/Photos/kept.jpg").is_empty());

    network.send_replace(false);
    device.finish().await;
    assert_eq!(server.control.read("/New/big.bin").unwrap(), "content");
    assert!(!device.files.status().unwrap().saving);
    eventually(|| device.files.about(photos.id).is_ok() && !server.control.asked("/Photos/kept.jpg").is_empty()).await;
}

#[tokio::test]
async fn an_upload_stops_when_the_network_begins_to_cost_money() {
    let server = TestServer::empty().unwrap();
    let (network, costly) = tokio::sync::watch::channel(true);
    let device = device_with(&server, false, Options { costly: Some(costly), ..quick() });
    let film = "a long film ".repeat(1 << 20);
    device.write("/film.mp4", &film).await.unwrap();
    server.control.fall_silent();
    network.send_replace(false);
    eventually(|| !device.files.status().unwrap().transfers.is_empty()).await;
    network.send_replace(true);
    eventually(|| device.files.status().is_ok_and(|status| status.transfers.is_empty() && status.saving)).await;
    server.control.come_back();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(server.control.read("/film.mp4").is_none());
    network.send_replace(false);
    device.finish().await;
    assert_eq!(server.control.read("/film.mp4").unwrap(), film);
}

/// The server has the whole file and is about to say so. Whoever stops then does not know which version is there, and
/// the next change looks like one of somebody else.
#[tokio::test]
async fn an_upload_that_may_have_arrived_goes_on_when_the_network_begins_to_cost_money() {
    let server = TestServer::empty().unwrap();
    let (network, costly) = tokio::sync::watch::channel(false);
    let device = device_with(&server, false, Options { costly: Some(costly), ..quick() });
    device.write("/Letter.txt", "one").await.unwrap();
    device.finish().await;
    server.control.fail([Fault::Busy(Duration::from_secs(1))]);
    device.write("/Letter.txt", "two").await.unwrap();
    eventually(|| !device.files.status().unwrap().transfers.is_empty()).await;
    network.send_replace(true);
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    device.write("/Letter.txt", "three").await.unwrap();
    network.send_replace(false);
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Letter.txt", "three")]));
    assert!(device.files.status().unwrap().conflicts.is_empty());
}

#[tokio::test]
async fn names_that_a_person_has_excluded_stay_here() {
    let server = TestServer::empty().unwrap();
    server.control.write("/old.tmp", "one");
    let never = Never::new(["node_modules", "*.tmp"]);
    let mut device = device_with(&server, false, Options { never, ..quick() });
    device.write("/old.tmp", "two").await.unwrap();
    device.write("/new.tmp", "x").await.unwrap();
    device.write("/Letter.txt", "x").await.unwrap();
    let folder = device.files.create_folder(Files::ROOT, "node_modules").unwrap();
    drop(device.files.create_file(folder.id, "a.js").unwrap());
    device.files.create_folder(folder.id, "deep").unwrap();
    device.finish().await;
    // What the server has already goes on as before.
    assert_eq!(on_server(&server), texts(&[("/Letter.txt", "x"), ("/old.tmp", "two")]));
    assert_eq!(device.files.about(folder.id).unwrap().state, State::Here);
    assert_eq!(device.files.status().unwrap().waiting_changes, 0);
    device.rename("/new.tmp", "/new.txt").await.unwrap();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Letter.txt", "x"), ("/new.txt", "x"), ("/old.tmp", "two")]));

    // Without the pattern, everything goes on its way.
    device.options.never = Never::default();
    let device = device.restart().await;
    device.finish().await;
    let all = [("/node_modules/", ""), ("/node_modules/a.js", ""), ("/node_modules/deep/", "")];
    assert!(texts(&all).iter().all(|each| on_server(&server).contains(each)), "{:?}", on_server(&server));
}

#[tokio::test]
async fn whatever_the_server_does_not_know_is_counted() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Old");
    for name in ["/Old/a.txt", "/b.txt", "/c.txt", "/d.txt"] {
        server.control.write(name, "text");
    }
    let device = device(&server);
    for folder in ["/", "/Old"] {
        device.names(folder).await;
    }
    device.read("/b.txt").await.unwrap();
    server.control.fall_silent();
    let waiting = || device.files.status().unwrap().waiting_changes;
    assert_eq!(waiting(), 0);
    device.rename("/Old", "/New").await.unwrap();
    assert_eq!(waiting(), 1);
    device.rename("/b.txt", "/New/b.txt").await.unwrap();
    device.write("/New/b.txt", "changed").await.unwrap();
    device.remove("/c.txt").await.unwrap();
    assert_eq!(waiting(), 3);
    // The trash of Linux stays here, with everything in it.
    let trash = device.files.create_folder(Files::ROOT, ".Trash-1000").unwrap();
    drop(device.files.create_file(trash.id, "note").unwrap());
    device.rename("/d.txt", "/.Trash-1000/d.txt").await.unwrap();
    assert_eq!(waiting(), 3);
    server.control.come_back();
    device.finish().await;
    assert_eq!(waiting(), 0);
    let wanted = [("/New/", ""), ("/New/a.txt", "text"), ("/New/b.txt", "changed"), ("/d.txt", "text")];
    assert_eq!(on_server(&server), texts(&wanted));
}

#[tokio::test]
async fn files_can_be_kept_here_and_others_make_room() {
    let server = TestServer::empty().unwrap();
    let text = "x".repeat(3 << 20);
    for folder in ["/Kept", "/Kept/Deep", "/Others"] {
        server.control.create_folder(folder);
        for number in 0..4 {
            server.control.write(&format!("{folder}/{number}.txt"), text.clone());
        }
    }
    let device = device_with(&server, false, Options { limit: 7 << 20, ..quick() });
    let kept = device.files.at("/Kept").await.unwrap();
    device.files.keep(kept.id, true).unwrap();
    let start = Instant::now();
    loop {
        let item = device.files.at("/Kept/Deep/3.txt").await.unwrap();
        if item.state == State::Both {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{item:?}");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    for number in 0..4 {
        device.read(&format!("/Others/{number}.txt")).await.unwrap();
    }
    tokio::time::sleep(Duration::from_secs(5)).await;
    let here = device.files.status().unwrap().here;
    assert!((24 << 20..=(24 << 20) + (7 << 20)).contains(&here), "{here}");
    server.control.fall_silent();
    assert_eq!(device.read("/Kept/Deep/0.txt").await.unwrap(), text);
    device.files.free(kept.id).unwrap();
    assert!(device.files.status().unwrap().here <= 7 << 20);
}

#[tokio::test]
async fn a_file_that_was_open_when_everything_ended_replaces_nothing() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "the old letter");
    let device = device(&server);
    let id = device.files.at("/Letter.txt").await.unwrap().id;
    let handle = device.files.open_file(id, true).unwrap();
    device.files.write(&handle, 0, b"the new").await.unwrap();
    // No close: the program and Mountli end at the same time.
    std::mem::forget(handle);
    let dir = tempfile::tempdir().unwrap();
    for file in std::fs::read_dir(device.dir.path()).unwrap().flatten() {
        if file.file_type().unwrap().is_file() {
            std::fs::copy(file.path(), dir.path().join(file.file_name())).unwrap();
        }
    }
    std::fs::create_dir(dir.path().join("content")).unwrap();
    for file in std::fs::read_dir(device.dir.path().join("content")).unwrap().flatten() {
        std::fs::copy(file.path(), dir.path().join("content").join(file.file_name())).unwrap();
    }
    let files = Files::open(dir.path(), storage(&server, false), quick()).unwrap();
    let names = common::names(files.list(Files::ROOT).await.unwrap());
    assert_eq!(names.len(), 2, "{names:?}");
    files.finished().await.unwrap();
    let found: Vec<_> = on_server(&server).into_iter().map(|(_, text)| text).collect();
    assert_eq!(found, ["the new letter", "the old letter"]);
}

#[tokio::test]
async fn a_program_hears_what_is_not_possible() {
    let server = TestServer::empty().unwrap();
    let device = device(&server);
    device.files.create_folder(Files::ROOT, "Plans").unwrap();
    let plans = device.files.at("/Plans").await.unwrap().id;
    device.write("/Plans/A.txt", "a").await.unwrap();
    assert_eq!(device.files.create_folder(Files::ROOT, "Plans").unwrap_err(), Error::Exists);
    assert!(matches!(device.files.remove(plans, false), Err(Error::Refused(_))));
    assert!(matches!(device.files.rename(plans, plans, "Inside", false), Err(Error::Refused(_))));
    assert!(device.files.create_folder(Files::ROOT, "a/b").is_err());
    assert_eq!(device.files.at("/Nothing").await.unwrap_err(), Error::Absent);
    let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
    let letter = device.files.at("/Plans/A.txt").await.unwrap().id;
    device.files.set_modified(letter, time).unwrap();
    device.finish().await;
    assert_eq!(device.files.about(letter).unwrap().modified, time);
}

#[tokio::test]
async fn a_folder_can_move_into_the_one_that_takes_its_name() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    server.control.write("/Work/a.txt", "a");
    let device = device(&server);
    let files = &device.files;
    files.list(Files::ROOT).await.unwrap();
    let old = files.at("/Work").await.unwrap().id;
    let new = files.create_folder(Files::ROOT, "New").unwrap().id;
    let inner = files.create_folder(new, "Archive").unwrap().id;
    files.rename(old, inner, "Old", false).unwrap();
    files.rename(new, Files::ROOT, "Work", false).unwrap();
    device.finish().await;
    assert_eq!(server.control.read("/Work/Archive/Old/a.txt").unwrap(), "a");
    assert!(server.control.all().keys().all(|path| !path.contains(".mountli-")));
}

#[tokio::test]
async fn a_knot_that_somebody_else_cuts_does_not_stop_the_rest() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    server.control.write("/Work/a.txt", "a");
    let options = Options { fresh: Duration::from_secs(60), ..quick() };
    let device = device_with(&server, false, options);
    let files = &device.files;
    files.list(Files::ROOT).await.unwrap();
    let old = files.at("/Work").await.unwrap().id;
    // The old folder goes into the new one that takes its name, but on the server it is not there any more, and
    // nobody here knows that yet.
    server.control.rename("/Work", "/Elsewhere");
    let new = files.create_folder(Files::ROOT, "New").unwrap().id;
    files.rename(old, new, "Old", false).unwrap();
    files.rename(new, Files::ROOT, "Work", false).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let letter = device.dir.path().join("letter");
    std::fs::write(&letter, "one").unwrap();
    files.add(Files::ROOT, "Letter.txt", &letter, SystemTime::now()).await.unwrap();
    tokio::time::timeout(Duration::from_secs(10), files.finished()).await.expect("nothing goes on").unwrap();
    assert_eq!(server.control.read("/Letter.txt").unwrap(), "one");
    assert_eq!(server.control.read("/Elsewhere/a.txt").unwrap(), "a");
}

#[tokio::test]
async fn a_folder_is_replaced_by_one_that_takes_something_out_of_it() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    server.control.write("/Work/a.txt", "a");
    server.control.write("/Work/b.txt", "b");
    let device = device(&server);
    let files = &device.files;
    let old = files.at("/Work").await.unwrap().id;
    let letter = files.at("/Work/a.txt").await.unwrap().id;
    let new = files.create_folder(Files::ROOT, "New").unwrap().id;
    let inner = files.create_folder(new, "Archive").unwrap().id;
    files.rename(letter, inner, "a.txt", false).unwrap();
    files.remove(old, true).unwrap();
    files.rename(new, Files::ROOT, "Work", false).unwrap();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Work/", ""), ("/Work/Archive/", ""), ("/Work/Archive/a.txt", "a")]));
}

#[tokio::test]
async fn a_folder_that_comes_back_in_the_middle_of_a_swap_has_its_name() {
    let server = TestServer::empty().unwrap();
    for name in ["One", "Two"] {
        server.control.create_folder(&format!("/{name}"));
        server.control.write(&format!("/{name}/Letter.txt"), name);
    }
    let device = device(&server);
    let files = &device.files;
    let (one, two) = (files.at("/One").await.unwrap().id, files.at("/Two").await.unwrap().id);
    assert_eq!((files.list(one).await.unwrap().len(), files.list(two).await.unwrap().len()), (1, 1));
    // The first step parks one of the folders. The server refuses the next ones.
    server.control.fail(iter::once(Fault::None).chain(iter::repeat_n(Fault::Refused(503), 1000)));
    files.rename(one, Files::ROOT, "Three", false).unwrap();
    files.rename(two, Files::ROOT, "One", false).unwrap();
    files.rename(one, Files::ROOT, "Two", false).unwrap();
    let parked = loop {
        let all = server.control.all();
        if let Some(path) = all.into_keys().find(|path| path.starts_with("/.mountli-") && !path[1..].contains('/')) {
            break path;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    };
    let inside = server.control.read(&format!("{parked}/Letter.txt")).unwrap();
    let (id, name) = if inside == "One" { (one, "Two") } else { (two, "One") };
    files.remove(id, true).unwrap();
    server.control.write(&format!("{parked}/New.txt"), "new");
    server.control.fail_no_more();
    device.finish().await;
    let all = on_server(&server);
    assert!(all.contains(&(format!("/{name}/New.txt"), "new".to_owned())), "{all:?}");
    assert!(!all.iter().any(|(path, _)| path.contains(".mountli-")), "{all:?}");
}

#[tokio::test]
async fn deleted_during_an_upload_and_brought_back() {
    let server = TestServer::empty().unwrap();
    let device = device(&server);
    device.files.create_folder(Files::ROOT, "Work").unwrap();
    device.write("/Work/Letter.txt", "one").await.unwrap();
    device.finish().await;
    assert_eq!(device.names("/Work").await, ["Letter.txt"]);
    let folder = device.files.at("/Work").await.unwrap().id;
    let letter = device.files.at("/Work/Letter.txt").await.unwrap().id;
    server.control.fall_silent();
    for text in ["second", "the third one"] {
        device.files.set_size(letter, 0).await.unwrap();
        let handle = device.files.open_file(letter, true).unwrap();
        device.files.write(&handle, 0, text.as_bytes()).await.unwrap();
        drop(handle);
        while device.files.status().unwrap().transfers.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
    device.files.remove(folder, true).unwrap();
    // Somebody else still works in there, so the folder comes back.
    server.control.write("/Work/New.txt", "new");
    server.control.come_back();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Work/", ""), ("/Work/Letter.txt", "second"), ("/Work/New.txt", "new")]));
    assert_eq!(device.read("/Work/Letter.txt").await.unwrap(), "second");
    assert!(device.files.status().unwrap().problems.is_empty());
}

#[tokio::test]
async fn nobody_loses_what_arrives_while_a_folder_is_deleted() {
    for answer in [Fault::None, Fault::LostAnswer] {
        let server = TestServer::empty().unwrap();
        server.control.create_folder("/Work");
        server.control.write("/Work/Letter.txt", "letter");
        let device = device(&server);
        assert_eq!(device.names("/Work").await, ["Letter.txt"]);
        // The folder leaves its place, and the server does not do more for the moment.
        server.control.fail(iter::once(answer).chain(iter::repeat_n(Fault::Refused(503), 1000)));
        device.remove("/Work").await.unwrap();
        while !server.control.history().iter().any(|request| request.ends_with(" 503")) {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let away = server.control.all().into_keys().find(|path| path.ends_with("/Letter.txt")).unwrap();
        // Somebody who had the file open all the time saves it now, before this device tries again.
        server.control.write(&away, "another letter");
        server.control.fail_no_more();
        device.finish().await;
        assert_eq!(on_server(&server), texts(&[("/Work/", ""), ("/Work/Letter.txt", "another letter")]), "{answer:?}");
        assert_eq!(device.read("/Work/Letter.txt").await.unwrap(), "another letter");
    }
}

#[tokio::test]
async fn what_took_the_name_first_survives_when_the_folder_is_deleted_at_that_moment() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    server.control.write("/Letter.txt", "mine");
    let device = device(&server);
    let work = device.files.list(Files::ROOT).await.unwrap().into_iter().find(|item| item.folder).unwrap();
    device.names("/Work").await;
    // Nobody here has seen this one.
    server.control.write("/Work/Letter.txt", "other");
    device.rename("/Letter.txt", "/Work/Letter.txt").await.unwrap();
    while !server.control.history().iter().any(|request| request.ends_with(" 412")) {
        tokio::task::yield_now().await;
    }
    // Mountli is just finding out what has the name there.
    server.control.fall_silent();
    device.files.remove(work.id, true).unwrap();
    server.control.come_back();
    device.finish().await;
    assert!(on_server(&server).contains(&("/Work/Letter.txt".to_owned(), "other".to_owned())));
    assert_eq!(device.read("/Work/Letter.txt").await.unwrap(), "other");
}

#[tokio::test]
async fn what_got_a_hidden_name_is_still_there_when_the_folder_around_it_moves() {
    let server = TestServer::empty().unwrap();
    for folder in ["/Work", "/Work/Trip"] {
        server.control.create_folder(folder);
    }
    server.control.write("/Work/Trip/a.txt", "one");
    let device = device(&server);
    for folder in ["/", "/Work", "/Work/Trip"] {
        device.names(folder).await;
    }
    // Nobody here has seen this one. It is in the folder that gets a hidden name, and the answer to that gets lost.
    server.control.write("/Work/Trip/b.txt", "two");
    server.control.fail([Fault::LostAnswer].into_iter().chain(iter::repeat_n(Fault::Refused(503), 1000)));
    device.remove("/Work/Trip").await.unwrap();
    while !server.control.all().keys().any(|path| path.contains(AWAY)) {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    server.control.rename("/Work", "/Done");
    server.control.fail_no_more();
    device.finish().await;
    device.names("/").await;
    device.finish().await;
    assert_eq!(device.names("/").await, ["Done"]);
    let texts: Vec<_> = server.control.all().into_values().flatten().collect();
    assert!(texts.iter().any(|text| text == "two"), "{:?}", server.control.all().keys());
}

#[tokio::test]
async fn a_program_never_gets_parts_of_two_versions() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    server.control.write("/Work/Letter.txt", "the first");
    let device = device(&server);
    let id = device.files.at("/Work/Letter.txt").await.unwrap().id;
    let old = device.files.open_file(id, false).unwrap();
    server.control.write("/Work/Letter.txt", "the second version");
    device.names("/Work").await;
    // The file here is already the new one, but this program has opened the old one.
    assert_eq!(device.files.read(&old, 0..9).await, Err(Error::Changed));
    assert_eq!(device.read("/Work/Letter.txt").await.unwrap(), "the second version");

    // The folder was deleted here and comes back, because somebody has changed something in it.
    server.control.fail(iter::repeat_n(Fault::Refused(503), 1000));
    device.remove("/Work").await.unwrap();
    server.control.write("/Work/Letter.txt", "the third, which is longer");
    server.control.write("/Work/New.txt", "new");
    server.control.fail_no_more();
    for _ in 0..500 {
        match device.read("/Work/Letter.txt").await {
            Ok(text) => assert_eq!(text, "the third, which is longer"),
            Err(error) => assert!(matches!(error, Error::Absent | Error::Changed), "{error}"),
        }
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    device.finish().await;
    assert_eq!(device.read("/Work/Letter.txt").await.unwrap(), "the third, which is longer");
}

#[tokio::test]
async fn a_restart_does_not_forget_what_was_moved_aside() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    server.control.write("/Work/Letter.txt", "letter");
    let device = device(&server);
    assert_eq!(device.names("/Work").await, ["Letter.txt"]);
    server.control.fail(iter::once(Fault::LostAnswer).chain(iter::repeat_n(Fault::Refused(503), 1000)));
    device.remove("/Work").await.unwrap();
    while !server.control.history().iter().any(|request| request.ends_with(" 503")) {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let device = device.restart().await;
    let away = server.control.all().into_keys().find(|path| path.ends_with("/Letter.txt")).unwrap();
    assert!(away.starts_with("/.mountli-away-"));
    server.control.write(&away, "another letter");
    server.control.fail_no_more();
    device.finish().await;
    assert_eq!(on_server(&server), texts(&[("/Work/", ""), ("/Work/Letter.txt", "another letter")]));
}

#[tokio::test]
async fn what_disappears_while_it_was_moved_aside_is_not_looked_for_forever() {
    let server = TestServer::empty().unwrap();
    for name in ["One", "Two"] {
        server.control.write(&format!("/{name}.txt"), name);
        server.control.create_folder(&format!("/{name}"));
        server.control.write(&format!("/{name}/Letter.txt"), name);
    }
    for (one, two) in [("One.txt", "Two.txt"), ("One", "Two")] {
        let device = device(&server);
        let files = &device.files;
        let id = async |name: &str| files.at(&format!("/{name}")).await.unwrap().id;
        let (first, second) = (id(one).await, id(two).await);
        if one == "One" {
            assert_eq!((device.names("/One").await.len(), device.names("/Two").await.len()), (1, 1));
        }
        // They swap their names, so one of them gets a hidden one. Then the server refuses the next steps.
        let before = server.control.history().len();
        server.control.fail(iter::once(Fault::None).chain(iter::repeat_n(Fault::Refused(503), 1000)));
        files.rename(first, Files::ROOT, "Three", false).unwrap();
        files.rename(second, Files::ROOT, one, false).unwrap();
        files.rename(first, Files::ROOT, two, false).unwrap();
        while !server.control.history()[before..].iter().any(|request| request.ends_with(" 503")) {
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        let away = server.control.all().into_keys().find(|path| path.starts_with("/.mountli-away-")).unwrap();
        // Somebody cleans up on the server.
        server.control.remove(&away);
        server.control.fail_no_more();
        device.finish().await;
        let names = device.names("/").await;
        let there: Vec<_> = server.control.all().into_keys().filter(|path| path.matches('/').count() == 1).collect();
        assert_eq!(names.iter().map(|name| format!("/{name}")).collect::<Vec<_>>(), there);
        assert_eq!(names.iter().filter(|name| [one, two].contains(&name.as_str())).count(), 1, "{names:?}");
    }
}

#[tokio::test]
async fn what_somebody_replaces_right_after_it_moved_is_not_looked_for_forever() {
    let check = async |direct: bool, changed: bool| {
        let server = TestServer::empty().unwrap();
        let device = device_with(&server, direct, quick());
        let start = if direct { "/remote.php/dav" } else { "" };
        for name in ["One", "Two"] {
            server.control.write(&format!("{start}/{name}.txt"), name);
        }
        let files = &device.files;
        let (one, two) = (files.at("/One.txt").await.unwrap().id, files.at("/Two.txt").await.unwrap().id);
        // They swap their names, so one of them gets a hidden one. It also leaves that again, but nobody hears of it.
        server.control.fail([Fault::None, Fault::None, Fault::LostAnswer]);
        files.rename(one, Files::ROOT, "Three.txt", false).unwrap();
        files.rename(two, Files::ROOT, "One.txt", false).unwrap();
        files.rename(one, Files::ROOT, "Two.txt", false).unwrap();
        let swapped = async {
            while on_server(&server) != texts(&[("/One.txt", "Two"), ("/Two.txt", "One")]) {
                tokio::time::sleep(Duration::from_millis(2)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(10), swapped).await.unwrap();
        let (name, other) = if server.control.changed()[0] == format!("MOVE {start}/One.txt") {
            ("Two", ("/One.txt", "Two"))
        } else {
            ("One", ("/Two.txt", "One"))
        };
        // After an interruption, the next attempt takes a few seconds.
        server.control.write(&format!("{start}/{name}.txt"), "somebody else");
        if changed {
            device.write(&format!("/{name}.txt"), "changed here").await.unwrap();
        }
        device.finish().await;
        device.names("/").await;
        device.finish().await;
        let (path, names) = (format!("/{name}.txt"), device.names("/").await);
        let mut wanted = vec![other, (path.as_str(), "somebody else")];
        let start = format!("{name} (from this device, ");
        let mine = names.iter().find(|name| name.starts_with(&start)).map(|name| format!("/{name}"));
        wanted.extend(mine.as_deref().map(|mine| (mine, "changed here")));
        wanted.sort_unstable();
        assert_eq!(on_server(&server), texts(&wanted), "direct: {direct}");
        assert_eq!((names.len(), mine.is_some()), (wanted.len(), changed), "{names:?}");
        assert_eq!(device.read(&path).await.unwrap(), "somebody else");
    };
    tokio::join!(check(false, false), check(false, true), check(true, false), check(true, true));
}

#[tokio::test]
async fn something_moved_aside_can_take_the_name_of_the_folder_it_is_in() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    for name in ["One", "Two"] {
        server.control.create_folder(&format!("/Work/{name}"));
        server.control.write(&format!("/Work/{name}/Letter.txt"), name);
    }
    let device = device(&server);
    let files = &device.files;
    let work = files.at("/Work").await.unwrap().id;
    let (one, two) = (files.at("/Work/One").await.unwrap().id, files.at("/Work/Two").await.unwrap().id);
    assert_eq!((files.list(one).await.unwrap().len(), files.list(two).await.unwrap().len()), (1, 1));
    // They swap their names. One of them gets a hidden one, and the server refuses the next steps.
    server.control.fail(iter::once(Fault::None).chain(iter::repeat_n(Fault::Refused(503), 1000)));
    files.rename(one, work, "Three", false).unwrap();
    files.rename(two, work, "One", false).unwrap();
    files.rename(one, work, "Two", false).unwrap();
    while !server.control.history().iter().any(|request| request.ends_with(" 503")) {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let all = server.control.all();
    let parked = if all.contains_key("/Work/One") { two } else { one };
    files.rename(parked, Files::ROOT, "Out", false).unwrap();
    files.remove(work, true).unwrap();
    files.rename(parked, Files::ROOT, "Work", false).unwrap();
    server.control.fail_no_more();
    device.finish().await;
    let name = if parked == one { "One" } else { "Two" };
    assert_eq!(on_server(&server), texts(&[("/Work/", ""), ("/Work/Letter.txt", name)]));
}

#[tokio::test]
async fn a_folder_disappears_on_both_sides_while_a_file_in_it_is_open() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    server.control.create_folder("/Work/Deep");
    server.control.write("/Work/Deep/Letter.txt", "letter");
    let device = device(&server);
    assert_eq!(device.read("/Work/Deep/Letter.txt").await.unwrap(), "letter");
    let letter = device.files.at("/Work/Deep/Letter.txt").await.unwrap().id;
    let handle = device.files.open_file(letter, true).unwrap();
    server.control.fail(iter::repeat_n(Fault::Refused(503), 1000));
    device.remove("/Work").await.unwrap();
    server.control.remove("/Work");
    assert!(device.names("/").await.is_empty());
    device.check();
    drop(handle);
    server.control.fail_no_more();
    device.finish().await;
    assert_eq!(on_server(&server), []);
    assert!(device.names("/").await.is_empty());
}

/// Whether some file on the server still has this content.
fn there(server: &TestServer, text: &str) -> bool {
    server.control.all().into_values().flatten().any(|content| content == text)
}

#[tokio::test]
async fn a_folder_that_was_moved_aside_is_looked_into_before_the_one_around_it_goes() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    server.control.create_folder("/Work/Inner");
    server.control.write("/Work/Inner/Old.txt", "old");
    let device = device(&server);
    assert_eq!((device.names("/Work").await.len(), device.names("/Work/Inner").await.len()), (1, 1));
    // It leaves its place, and then the server refuses to delete it.
    server.control.fail(iter::once(Fault::None).chain(iter::repeat_n(Fault::Refused(503), 1000)));
    device.remove("/Work/Inner").await.unwrap();
    while !server.control.history().iter().any(|request| request.ends_with(" 503")) {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    let away = server.control.all().into_keys().find(|path| path.ends_with("/Old.txt")).unwrap();
    server.control.write(&away.replace("Old", "New"), "from somebody who still had it open");
    device.remove("/Work").await.unwrap();
    server.control.fail_no_more();
    device.finish().await;
    assert!(there(&server, "from somebody who still had it open"), "{:?}", server.control.history());
    assert_eq!(device.names("/Work/Inner").await, ["New.txt", "Old.txt"]);
}

#[tokio::test]
async fn a_folder_that_came_back_without_an_answer_can_be_deleted_again() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    server.control.write("/Work/Letter.txt", "letter");
    let device = device(&server);
    assert_eq!(device.names("/Work").await, ["Letter.txt"]);
    let (work, letter) =
        (device.files.at("/Work").await.unwrap().id, device.files.at("/Work/Letter.txt").await.unwrap().id);
    server.control.fail(iter::once(Fault::None).chain(iter::repeat_n(Fault::Refused(503), 1000)));
    device.remove("/Work").await.unwrap();
    while !server.control.history().iter().any(|request| request.ends_with(" 503")) {
        tokio::time::sleep(Duration::from_millis(2)).await;
    }
    // Somebody else still works in there, so the folder gets its name back. The answer to that is lost.
    let away = server.control.all().into_keys().find(|path| path.ends_with("/Letter.txt")).unwrap();
    server.control.write(&away.replace("Letter", "New"), "new");
    server.control.fail_no_more();
    server.control.fail([Fault::LostAnswer]);
    while !server.control.all().contains_key("/Work") {
        device.files.wake();
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    device.files.rename(letter, Files::ROOT, "Letter.txt", false).unwrap();
    device.files.remove(work, true).unwrap();
    device.finish().await;
    assert!(there(&server, "letter") && there(&server, "new"), "{:?}{}", server.control.history(), device.rows());
    let (here, all) = (device.names("/").await, server.control.all());
    assert!(here.iter().all(|name| all.contains_key(&format!("/{name}"))), "{here:?} {:?}", all.keys());
}

#[tokio::test]
async fn a_new_version_survives_when_the_old_one_is_moved_and_deleted_at_the_same_moment() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/Work");
    server.control.write("/Work/Letter.txt", "old");
    // Nobody looks on its own account, so this device does not hear about the change.
    let device = device_with(&server, false, Options { fresh: Duration::from_secs(600), ..quick() });
    assert_eq!(device.names("/Work").await, ["Letter.txt"]);
    server.control.write("/Work/Letter.txt", "a new version");
    server.control.fall_silent();
    device.rename("/Work/Letter.txt", "/Work/Answer.txt").await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    device.remove("/Work").await.unwrap();
    server.control.come_back();
    device.finish().await;
    assert!(there(&server, "a new version"), "{:?}{}", server.control.history(), device.rows());
}

#[tokio::test]
async fn an_earlier_version_comes_back_and_the_last_one_becomes_an_earlier_one() {
    let server = TestServer::empty().unwrap();
    for folder in ["", "/dav", "/dav/files", "/dav/files/bea", "/dav/files/bea/Work & more"] {
        server.control.create_folder(&format!("/remote.php{folder}"));
    }
    let address = format!("{}/remote.php/dav/files/bea", server.address());
    let target = Target::new(Provider::WebDav, &[("address", &address)]);
    assert!(target.keeps_versions());
    let connect = |read_only| {
        let dir = tempfile::tempdir().unwrap();
        let storage = Storage::new(&target, &Secrets::default()).unwrap();
        (Files::open(dir.path(), storage, Options { read_only, ..quick() }).unwrap(), dir)
    };
    let on_server = "/remote.php/dav/files/bea/Work & more/Plan 100%.txt";
    for text in ["first", "second one", "third"] {
        server.control.write(on_server, text);
    }
    let ((files, _dir), (other, _other)) = (connect(false), connect(true));
    let id = files.at("/Work & more/Plan 100%.txt").await.unwrap().id;
    let text = async |files: &Files| {
        let item = files.at("/Work & more/Plan 100%.txt").await.unwrap();
        let handle = files.open_file(item.id, false).unwrap();
        String::from_utf8(files.read(&handle, 0..item.size).await.unwrap().to_vec()).unwrap()
    };
    assert_eq!((text(&files).await, text(&other).await), ("third".to_owned(), "third".to_owned()));
    let found = files.versions(id).await.unwrap();
    assert_eq!(found.iter().map(|version| version.size).collect::<Vec<_>>(), [10, 5]);

    files.restore(id, &found[0].id).await.unwrap();
    assert_eq!((text(&files).await, text(&other).await), ("second one".to_owned(), "second one".to_owned()));
    let sizes: Vec<_> = files.versions(id).await.unwrap().iter().map(|version| version.size).collect();
    assert_eq!(sizes, [5, 10, 5], "the last one can come back as well");

    // Nobody else's work is replaced, and no change that is still on its way.
    let id_there = other.at("/Work & more/Plan 100%.txt").await.unwrap().id;
    assert!(matches!(other.restore(id_there, &found[1].id).await, Err(Error::Refused(_))));
    assert_eq!(files.restore(id, "not there").await, Err(Error::Absent));
    let handle = files.open_file(id, true).unwrap();
    files.write(&handle, 0, b"now").await.unwrap();
    assert!(matches!(files.restore(id, &found[1].id).await, Err(Error::Refused(_))));
    drop(handle);

    // An SSH server has nothing like that, and Apache neither.
    let plain = device(&server);
    plain.write("/Letter.txt", "one").await.unwrap();
    plain.finish().await;
    let id = plain.files.at("/Letter.txt").await.unwrap().id;
    assert!(matches!(plain.files.versions(id).await, Err(Error::Refused(_))));
}

#[tokio::test]
async fn what_was_deleted_comes_back_and_is_seen_at_once() {
    let server = TestServer::empty().unwrap();
    for folder in ["", "/dav", "/dav/files", "/dav/files/bea"] {
        server.control.create_folder(&format!("/remote.php{folder}"));
    }
    let on_server = |path: &str| format!("/remote.php/dav/files/bea/Work{path}");
    for folder in ["", "/Trip 2026", "/Deep", "/Deep/er"] {
        server.control.create_folder(&on_server(folder));
    }
    for (file, text) in [("/Plan.txt", "first"), ("/Trip 2026/a.txt", "a"), ("/Deep/er/b.txt", "b")] {
        server.control.write(&on_server(file), text);
    }
    let address = format!("{}/remote.php/dav/files/bea", server.address());
    let target = Target::new(Provider::WebDav, &[("address", &address), ("folder", "Work")]);
    let connect = |read_only| {
        // Nobody looks at the server without a reason.
        let options = Options { fresh: Duration::from_secs(600), read_only, ..quick() };
        device_on(&server, Storage::new(&target, &Secrets::default()).unwrap(), options)
    };
    let (device, other) = (connect(false), connect(true));
    assert_eq!(device.names("/").await, ["Deep", "Plan.txt", "Trip 2026"]);
    device.remove("/Trip 2026").await.unwrap();
    device.remove("/Plan.txt").await.unwrap();
    device.finish().await;
    device.write("/Plan.txt", "second").await.unwrap();
    device.finish().await;
    server.control.remove(&on_server("/Deep/er/b.txt"));
    assert_eq!(device.names("/").await, ["Deep", "Plan.txt"]);

    // The folder has the name that people know, and not the one that Mountli gave it for a moment.
    let trash = device.files.trash().await.unwrap();
    let mut found: Vec<_> = trash.items.iter().map(|item| (&*item.name, &*item.place, item.folder)).collect();
    found.sort();
    assert_eq!(found, [("Plan.txt", "/", false), ("Trip 2026", "/", true), ("b.txt", "/Deep/er", false)]);
    let id = |name: &str| trash.items.iter().find(|item| item.name == name).unwrap().id.clone();

    // Whoever may only look sees the same, and nothing more.
    assert_eq!(other.files.trash().await.unwrap(), trash);
    assert!(matches!(other.files.recover(&id("Plan.txt")).await, Err(Error::Refused(_))));
    assert_eq!(other.files.trash().await.unwrap(), trash);

    assert_eq!(device.files.recover(&id("Plan.txt")).await.as_deref(), Ok("/Plan (restored).txt"));
    assert_eq!(device.files.recover(&id("Trip 2026")).await.as_deref(), Ok("/Trip 2026"));
    assert_eq!(device.names("/").await, ["Deep", "Plan (restored).txt", "Plan.txt", "Trip 2026"]);
    assert_eq!(device.read("/Plan (restored).txt").await.unwrap(), "first");
    assert_eq!(device.read("/Plan.txt").await.unwrap(), "second");
    assert_eq!(device.read("/Trip 2026/a.txt").await.unwrap(), "a");
    // Nobody has ever opened these folders here.
    assert_eq!(device.files.recover(&id("b.txt")).await.as_deref(), Ok("/Deep/er/b.txt"));
    server.control.fall_silent();
    assert_eq!(device.names("/Deep/er").await, ["b.txt"]);
    server.control.come_back();
    assert_eq!(device.files.recover(&id("b.txt")).await, Err(Error::Absent));

    // It is an ordinary folder again, and can go and come back once more.
    device.remove("/Trip 2026").await.unwrap();
    device.finish().await;
    let trash = device.files.trash().await.unwrap();
    assert_eq!(trash.items.iter().map(|item| &*item.name).collect::<Vec<_>>(), ["Trip 2026"]);
    assert_eq!(device.files.recover(&trash.items[0].id).await.as_deref(), Ok("/Trip 2026"));
    assert_eq!(device.read("/Trip 2026/a.txt").await.unwrap(), "a");
}

/// Most servers create what is missing on the way to a new folder. In an encrypted one, nothing like that is possible.
#[tokio::test]
async fn a_new_folder_brings_back_the_one_around_it() {
    let server = TestServer::empty().unwrap();
    let other = encrypted(&server, false);
    other.create_vault().await.unwrap();
    other.create_folder("/Trip").await.unwrap();
    // Nobody looks at the server without a reason.
    let options = Options { fresh: Duration::from_secs(600), ..quick() };
    let device = device_on(&server, encrypted(&server, false), options);
    assert_eq!(device.names("/").await, ["Trip"]);
    other.delete_folder("/Trip").await.unwrap();
    let trip = device.files.at("/Trip").await.unwrap().id;
    let photos = device.files.create_folder(trip, "Photos").unwrap().id;
    drop(device.files.create_file(photos, "a.txt").unwrap());
    device.finish().await;
    let there = on_storage(&encrypted(&server, false)).await;
    assert_eq!(there, texts(&[("/Trip/", ""), ("/Trip/Photos/", ""), ("/Trip/Photos/a.txt", "")]));
}

#[tokio::test]
async fn a_move_into_a_folder_that_is_gone_comes_to_an_end() {
    let server = TestServer::empty().unwrap();
    let other = encrypted(&server, false);
    other.create_vault().await.unwrap();
    other.create_folder("/Trip").await.unwrap();
    other.create_folder("/Letters").await.unwrap();
    let options = Options { fresh: Duration::from_secs(600), ..quick() };
    let device = device_on(&server, encrypted(&server, false), options);
    device.write("/Letters/a.txt", "one").await.unwrap();
    device.finish().await;
    assert_eq!(device.names("/").await, ["Letters", "Trip"]);
    other.delete_folder("/Trip").await.unwrap();
    device.rename("/Letters/a.txt", "/Trip/a.txt").await.unwrap();
    device.finish().await;
    let there = on_storage(&encrypted(&server, false)).await;
    assert_eq!(there, texts(&[("/Letters/", ""), ("/Trip/", ""), ("/Trip/a.txt", "one")]));
}

/// A program that is killed cleans up nothing. So this test starts itself once more, as a program of its own.
#[tokio::test]
async fn a_killed_program_leaves_no_encrypted_copy_behind() {
    let text = "a long letter ".repeat(300_000);
    if let (Ok(address), Ok(dir)) = (env::var("MOUNTLI_TEST_ADDRESS"), env::var("MOUNTLI_TEST_DIR")) {
        let files = Files::open(Path::new(&dir), encrypted_at(&address), quick()).unwrap();
        let handle = files.create_file(Files::ROOT, "Letter.txt").unwrap();
        files.write(&handle, 0, text.as_bytes()).await.unwrap();
        drop(handle);
        return tokio::time::sleep(Duration::from_secs(60)).await;
    }
    let server = TestServer::empty().unwrap();
    encrypted(&server, false).create_vault().await.unwrap();
    let dir = tempfile::tempdir().unwrap();
    let mut program = Command::new(env::current_exe().unwrap())
        .args(["--exact", "a_killed_program_leaves_no_encrypted_copy_behind"])
        .envs([("MOUNTLI_TEST_ADDRESS", server.address().as_ref()), ("MOUNTLI_TEST_DIR", dir.path().as_os_str())])
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    let copy = || {
        let all = fs::read_dir(dir.path().join("content")).into_iter().flatten().flatten();
        all.map(|file| file.path()).find(|path| path.file_name().unwrap().to_str().unwrap().starts_with(".mountli-"))
    };
    let start = Instant::now();
    while copy().is_none() && start.elapsed() < Duration::from_secs(30) {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    // From here on, the upload never ends.
    server.control.fall_silent();
    let complete = || copy().is_some_and(|path| fs::metadata(path).unwrap().len() > text.len() as u64);
    while !complete() && start.elapsed() < Duration::from_secs(30) {
        tokio::time::sleep(Duration::from_millis(1)).await;
    }
    program.kill().unwrap();
    program.wait().unwrap();
    assert!(complete());
    let copy = copy().unwrap();

    server.control.come_back();
    let files = Files::open(dir.path(), encrypted(&server, false), quick()).unwrap();
    assert!(!copy.exists());
    tokio::time::timeout(Duration::from_secs(30), files.finished()).await.unwrap().unwrap();
    assert_eq!(on_storage(&encrypted(&server, false)).await, texts(&[("/Letter.txt", &text)]));
}

/// A broken server can say any size. One such file must not take the others with it.
#[tokio::test]
async fn a_size_that_cannot_be_stops_only_this_file() {
    let server = TestServer::empty().unwrap();
    server.control.write("/Letter.txt", "one");
    let device = device(&server);
    for size in ["4611686018427387904", "18446744073709551615"] {
        let file = |name: &str, size: &str| {
            format!(
                "<d:response><d:href>/{name}</d:href><d:propstat><d:prop><d:resourcetype/><d:getcontentlength>{size}\
                 </d:getcontentlength><d:getetag>&quot;{size}&quot;</d:getetag><d:getlastmodified>Fri, 01 Jan 2027 \
                 10:00:00 GMT</d:getlastmodified></d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>"
            )
        };
        let top = "<d:response><d:href>/</d:href><d:propstat><d:prop><d:resourcetype><d:collection/></d:resourcetype>\
                   </d:prop><d:status>HTTP/1.1 200 OK</d:status></d:propstat></d:response>";
        server.control.list_once(&format!(
            "<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\">{top}{}{}</d:multistatus>",
            file("Huge.iso", size),
            file("Letter.txt", "3")
        ));
        let found = device.files.list(Files::ROOT).await.unwrap();
        let huge = found.iter().find(|item| item.name == "Huge.iso").unwrap();
        assert!(huge.size >= 1 << 40);
        // Some disks take even such a file. Then it is the server that has nothing.
        if let Ok(handle) = device.files.open_file(huge.id, false) {
            assert!(device.files.read(&handle, 0..10).await.is_err());
        }
        assert_eq!(device.read("/Letter.txt").await.unwrap(), "one");
    }
}

/// On an SSH server, a link can lead to the folder that it is in.
#[tokio::test]
async fn folders_without_an_end_are_not_kept_forever() {
    let server = TestServer::empty().unwrap();
    let mut path = String::new();
    for _ in 0..DEEPEST + 20 {
        path += "/a";
        server.control.create_folder(&path);
    }
    server.control.write(&format!("{path}/Letter.txt"), "one");
    server.control.write("/a/a/Letter.txt", "two");
    let device = device(&server);
    device.files.keep(Files::ROOT, true).unwrap();
    while device.files.status().unwrap().missing.is_empty() {
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    let missing = device.files.status().unwrap().missing;
    assert_eq!(missing.len(), 1, "{missing:?}");
    assert_eq!(missing[0].0.matches("/a").count(), DEEPEST + 1);
    server.control.fall_silent();
    assert_eq!(device.read("/a/a/Letter.txt").await.unwrap(), "two");
}
