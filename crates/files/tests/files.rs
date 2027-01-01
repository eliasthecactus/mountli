//! One device and one server.
#![allow(clippy::unwrap_used)]

mod common;

use std::time::{Duration, Instant, SystemTime};

use common::{device, device_with, on_server, quick, storage, texts};
use mountli_files::{Change, Choice, Files, Link, Options, State};
use mountli_storage::Error;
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
    assert_eq!((status.waiting_files, status.waiting_bytes), (2, 26));
    let device = device.restart().await;
    assert_eq!(device.read("/Letter.txt").await.unwrap(), "changed on the train");
    server.control.come_back();
    device.finish().await;
    let wanted = [("/Letter.txt", "changed on the train"), ("/New/", ""), ("/New/Note.txt", "a note")];
    assert_eq!(on_server(&server), texts(&wanted));
}

#[tokio::test]
async fn saving_as_programs_do_is_one_new_version() {
    let server = TestServer::empty().unwrap();
    server.control.create_folder("/remote.php");
    server.control.create_folder("/remote.php/dav");
    server.control.write("/remote.php/dav/Letter.txt", "one");
    let device = device_with(&server, true, quick());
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
    assert_eq!(server.control.changed(), ["DELETE /Many"]);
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
    assert_eq!((status.link, status.waiting_files), (Link::Online, 1));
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
