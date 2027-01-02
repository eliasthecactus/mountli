//! The trash of Nextcloud, Google Drive and Dropbox, imitated after their documentation. `servers.rs` does the most
//! important part once more with a real Nextcloud.
#![allow(clippy::unwrap_used)]

use std::collections::BTreeMap;

use mountli_storage::{
    Error, Provider, Secrets, Storage, Target, Trash,
    oauth::{Access, Service},
};
use mountli_testserver::{Fault, TestServer, accounts::Accounts};

const ACCOUNT: &str = "/remote.php/dav/files/bea";
const LIST: &str = "/drive/v3/files";

/// Name, old place, and size.
fn shown(trash: &Trash) -> Vec<(&str, &str, Option<u64>)> {
    trash.items.iter().map(|item| (item.name.as_str(), item.place.as_str(), item.size)).collect()
}

fn id(trash: &Trash, name: &str) -> String {
    trash.items.iter().find(|item| item.name == name).unwrap_or_else(|| panic!("{name}: {trash:?}")).id.clone()
}

/// A Nextcloud with these files. The text is the path.
fn nextcloud(files: &[&str]) -> TestServer {
    let server = TestServer::empty().unwrap();
    for folder in ["", "/dav", "/dav/files", "/dav/files/bea"] {
        server.control.create_folder(&format!("/remote.php{folder}"));
    }
    for file in files {
        for (end, _) in file.match_indices('/').skip(1) {
            let folder = format!("{ACCOUNT}{}", &file[..end]);
            if !server.control.all().contains_key(&folder) {
                server.control.create_folder(&folder);
            }
        }
        server.control.write(&format!("{ACCOUNT}{file}"), (*file).to_owned());
    }
    server
}

fn connect(server: &TestServer, folder: &str) -> Storage {
    let address = format!("{}{ACCOUNT}", server.address());
    let target = Target::new(Provider::WebDav, &[("address", &address), ("folder", folder)]);
    assert!(target.has_trash());
    Storage::new(&target, &Secrets::default()).unwrap()
}

/// What the account has outside of its trash, with the text of the files.
fn there(server: &TestServer) -> BTreeMap<String, String> {
    let all = server.control.all().into_iter();
    let text = |content: Option<_>| {
        content.map_or_else(String::new, |text: bytes::Bytes| String::from_utf8(text.to_vec()).unwrap())
    };
    all.filter_map(|(path, node)| Some((path.strip_prefix(ACCOUNT)?.to_owned(), text(node)))).collect()
}

fn delete(server: &TestServer, files: &[&str]) {
    for file in files {
        server.control.remove(&format!("{ACCOUNT}{file}"));
    }
}

#[tokio::test]
async fn nextcloud_shows_only_what_was_in_this_location() {
    let plan = "/Work & more/Grüsse/Plan 100% <1>.txt";
    let server =
        nextcloud(&[plan, "/Work & more/Grüsse/b.txt", "/Work & more/c.txt", "/Work & more 2/d.txt", "/e.txt"]);
    delete(&server, &[plan, "/Work & more/c.txt", "/Work & more 2/d.txt", "/e.txt", "/Work & more/Grüsse"]);

    let encoded = format!("{}{ACCOUNT}/Work%20%26%20more/", server.address());
    let target = Target::new(Provider::WebDav, &[("address", &encoded)]);
    for storage in [connect(&server, "Work & more"), Storage::new(&target, &Secrets::default()).unwrap()] {
        let trash = storage.trash().await.unwrap();
        let wanted = [
            ("Grüsse", "/", Some(26)),
            ("c.txt", "/", Some(18)),
            ("Plan 100% <1>.txt", "/Grüsse", Some(plan.len() as u64)),
        ];
        assert_eq!(shown(&trash), wanted);
        assert!(!trash.more);
        assert_eq!(trash.items.iter().map(|item| item.folder).collect::<Vec<_>>(), [true, false, false]);
        assert!(trash.items[0].deleted.unwrap().elapsed().unwrap_or_default().as_secs() < 60);
    }

    let (all, storage) = (connect(&server, "").trash().await.unwrap(), connect(&server, "Work & more"));
    assert_eq!(all.items.len(), 5);
    // Not even with its number.
    for name in ["d.txt", "e.txt"] {
        assert_eq!(storage.recover(&id(&all, name)).await, Err(Error::Absent), "{name}");
    }
    assert_eq!(storage.recover("../files/bea").await, Err(Error::Absent));
    assert_eq!(connect(&server, "").trash().await.unwrap(), all);

    // The file was deleted before the folder around it.
    assert_eq!(storage.recover(&id(&all, "Plan 100% <1>.txt")).await, Err(Error::NoFolder));
    assert_eq!(storage.recover(&id(&all, "Grüsse")).await.as_deref(), Ok("/Grüsse"));
    let path = storage.recover(&id(&all, "Plan 100% <1>.txt")).await;
    assert_eq!(path.as_deref(), Ok("/Grüsse/Plan 100% <1>.txt"));
    assert_eq!(there(&server)[plan], plan);
    assert_eq!(there(&server)["/Work & more/Grüsse/b.txt"], "/Work & more/Grüsse/b.txt");
    assert_eq!(shown(&storage.trash().await.unwrap()), [("c.txt", "/", Some(18))]);
    assert_eq!(storage.recover(&id(&all, "Grüsse")).await, Err(Error::Absent), "it is back already");
}

#[tokio::test]
async fn nextcloud_replaces_nothing() {
    let server = nextcloud(&["/Work/Plan.txt", "/Work/Trip/old.txt"]);
    delete(&server, &["/Work/Plan.txt", "/Work/Trip"]);
    server.control.write(&format!("{ACCOUNT}/Work/Plan.txt"), "a new one");
    server.control.create_folder(&format!("{ACCOUNT}/Work/Trip"));
    let storage = connect(&server, "");
    let trash = storage.trash().await.unwrap();
    assert_eq!(storage.recover(&id(&trash, "Plan.txt")).await.as_deref(), Ok("/Work/Plan (restored).txt"));
    assert_eq!(storage.recover(&id(&trash, "Trip")).await.as_deref(), Ok("/Work/Trip (restored)"));
    let there = there(&server);
    assert_eq!((&*there["/Work/Plan.txt"], &*there["/Work/Plan (restored).txt"]), ("a new one", "/Work/Plan.txt"));
    assert!(there.contains_key("/Work/Trip (restored)/old.txt") && !there.contains_key("/Work/Trip/old.txt"));
}

/// A Nextcloud puts it at the top of the account, where nobody looks for it.
#[tokio::test]
async fn without_its_folder_it_stays_in_the_trash_of_nextcloud() {
    let server = nextcloud(&["/Work/Trip/a.txt"]);
    delete(&server, &["/Work/Trip/a.txt", "/Work/Trip"]);
    server.control.write(&format!("{ACCOUNT}/Work/Trip"), "a file with the name of the folder");
    for folder in ["", "Work"] {
        let storage = connect(&server, folder);
        let trash = storage.trash().await.unwrap();
        assert_eq!(storage.recover(&id(&trash, "a.txt")).await, Err(Error::NoFolder), "{folder}");
        assert_eq!(storage.trash().await.unwrap(), trash, "{folder}");
    }
    delete(&server, &["/Work/Trip"]);
    let storage = connect(&server, "Work");
    let trash = storage.trash().await.unwrap();
    assert_eq!(storage.recover(&id(&trash, "a.txt")).await, Err(Error::NoFolder));
    assert_eq!(there(&server).keys().collect::<Vec<_>>(), ["", "/Work"]);
}

/// Whoever sees an empty trash believes that everything is lost.
#[tokio::test]
async fn an_answer_that_makes_no_sense_is_no_empty_trash_of_nextcloud() {
    let server = nextcloud(&["/a.txt", "/b.txt"]);
    delete(&server, &["/a.txt"]);
    let begin = r#"<?xml version="1.0"?><d:multistatus xmlns:d="DAV:" xmlns:nc="http://nextcloud.org/ns">"#;
    let item = |href: &str, about: &str| {
        format!("<d:response><d:href>{href}</d:href><d:propstat><d:prop>{about}</d:prop></d:propstat></d:response>")
    };
    let top = item("/remote.php/dav/trashbin/bea/trash/", "<d:resourcetype><d:collection/></d:resourcetype>");
    let file = "<nc:trashbin-filename>a</nc:trashbin-filename>";
    let place = |place: &str| {
        format!("{file}<nc:trashbin-original-location>{place}</nc:trashbin-original-location><d:resourcetype/>")
    };
    let good = item("/remote.php/dav/trashbin/bea/trash/a.d1", &place("a"));
    let end = "</d:multistatus>";
    for (why, answer) in [
        ("nothing at all", String::new()),
        ("a page", "<!DOCTYPE html><html><body>Please sign in</body></html>".to_owned()),
        ("not one word about the trash itself", format!("{begin}{end}")),
        ("only what is in it", format!("{begin}{good}{end}")),
        ("the end is missing", format!("{begin}{top}{good}")),
        ("the end of an item is missing", format!("{begin}{top}{}{end}", &good[..good.len() - 13])),
        ("nobody knows where it was", format!("{begin}{top}{}{end}", item("/x/a.d1", file))),
        ("a way out", format!("{begin}{top}{}{end}", item("/x/a.d1", &place("../../bea2/a")))),
        ("another list", format!("{begin}{top}{top}{end}")),
        ("an unknown sign", format!("{begin}{top}{}{end}", item("/x/a.d1", &place("a&what;")))),
    ] {
        server.control.list_once(&answer);
        // After an error, a location waits for a moment before it asks again. So everybody gets a new one.
        let found = connect(&server, "").trash().await;
        assert!(matches!(found, Err(Error::Unreachable(_))), "{why}: {found:?}");
    }
    let storage = connect(&server, "");
    server.control.list_once(&format!("{begin}{top}{good}{end}"));
    assert_eq!(shown(&storage.trash().await.unwrap()), [("a", "/", None)]);
    // And this one is really empty.
    server.control.list_once(&format!("{begin}{top}{end}"));
    assert_eq!(storage.trash().await, Ok(Trash::default()));
    assert_eq!(shown(&storage.trash().await.unwrap()), [("a.txt", "/", Some(6))]);
}

#[tokio::test]
async fn a_nextcloud_without_a_trash_says_so() {
    let server = nextcloud(&["/a.txt"]);
    let storage = connect(&server, "");
    assert_eq!(storage.trash().await, Ok(Trash::default()));
    server.control.turn_trash_off();
    assert_eq!(storage.trash().await, Err(Error::NoTrash));
    // This is something else, and no setting of the server helps.
    server.control.remove(ACCOUNT);
    assert_eq!(storage.trash().await, Err(Error::Absent));
}

/// A Nextcloud says that everything went well even if it did nothing.
#[tokio::test]
async fn what_did_not_come_back_from_nextcloud_is_an_error() {
    let server = nextcloud(&["/a.txt"]);
    delete(&server, &["/a.txt"]);
    let storage = connect(&server, "");
    let trash = storage.trash().await.unwrap();
    server.control.fail([Fault::Nothing]);
    let answer = storage.recover(&trash.items[0].id).await;
    assert!(matches!(answer, Err(Error::Refused(_))), "{answer:?}");
    assert_eq!(storage.trash().await.unwrap(), trash);
    // The same while another one has the name.
    server.control.write(&format!("{ACCOUNT}/a.txt"), "another one");
    server.control.fail([Fault::Nothing]);
    let answer = storage.recover(&trash.items[0].id).await;
    assert!(matches!(answer, Err(Error::Refused(_))), "{answer:?}");
    assert_eq!(there(&server)["/a.txt"], "another one");
}

#[tokio::test]
async fn a_long_trash_of_nextcloud_shows_the_newest() {
    let names: Vec<_> = (0..1_203).map(|number| format!("/{number}.txt")).collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    let server = nextcloud(&names);
    delete(&server, &names);
    let trash = connect(&server, "").trash().await.unwrap();
    assert!(trash.more);
    let found: Vec<_> = trash.items.iter().map(|item| format!("/{}", item.name)).collect();
    assert_eq!(found, names.iter().rev().take(500).copied().collect::<Vec<_>>());
}

/// Mountli gives a folder another name before it deletes it.
#[tokio::test]
async fn a_folder_that_mountli_has_deleted_comes_back_with_its_own_name() {
    for (others, wanted) in [(&[][..], "/Trip 1.5"), (&["/Trip 1.5", "/Trip 1.5 (restored)"], "/Trip 1.5 (restored 2)")]
    {
        let server = nextcloud(&["/Work/Trip 1.5/a.txt", "/Work/Trip 1.5/b.txt"]);
        let storage = connect(&server, "Work");
        let away = format!("/{}", storage.away("Trip 1.5"));
        storage.rename("/Trip 1.5", &away, true).await.unwrap();
        storage.delete_folder(&away).await.unwrap();
        let trash = storage.trash().await.unwrap();
        assert_eq!(shown(&trash), [("Trip 1.5", "/", Some(40))]);
        for other in others {
            storage.create_folder(other).await.unwrap();
        }
        assert_eq!(storage.recover(&trash.items[0].id).await.as_deref(), Ok(wanted));
        let there = there(&server);
        assert_eq!(there[&format!("/Work{wanted}/a.txt")], "/Work/Trip 1.5/a.txt");
        assert!(!there.keys().any(|path| path.contains(".mountli-")), "{there:?}");
    }
}

#[tokio::test]
async fn others_have_no_trash() {
    let server = nextcloud(&["/a.txt"]);
    let plain = Target::new(Provider::WebDav, &[("address", &server.address())]);
    let mut secrets = Secrets::default();
    secrets.0.insert("vault".to_owned(), "a public password".to_owned());
    let address = format!("{}{ACCOUNT}", server.address());
    let [cryptomator, rclone] = ["cryptomator", "rclone"]
        .map(|format| Target::new(Provider::WebDav, &[("address", &address), ("vault", format)]));
    for (target, secrets) in [(plain, Secrets::default()), (cryptomator, secrets.clone()), (rclone, secrets)] {
        assert!(!target.has_trash());
        let storage = Storage::new(&target, &secrets).unwrap();
        assert_eq!(storage.trash().await, Err(Error::NoTrash));
        assert_eq!(storage.recover("a.txt.d1").await, Err(Error::NoTrash));
        // The name of something encrypted is nobody's business.
        assert!(!storage.away("Trip").contains("Trip"));
    }
    for provider in [Provider::Sftp, Provider::Ftp, Provider::Smb, Provider::S3, Provider::OneDrive, Provider::PCloud] {
        assert!(!Target::new(provider, &[]).has_trash(), "{provider:?}");
    }
}

fn drive(accounts: &Accounts, provider: Provider, folder: &str) -> Storage {
    let mut service = Service::of(provider).unwrap();
    service.keys = format!("{}/keys", accounts.address());
    service.files = Some(accounts.address());
    let mut secrets = Secrets::default();
    secrets.0.insert("refresh".to_owned(), accounts.sign_in());
    let target = Target::new(provider, &[("client", "mountli"), ("folder", folder)]);
    assert!(target.has_trash());
    Storage::with(&target, &secrets, &Access { service: Some(service), ..Access::default() }).unwrap()
}

/// Files with their path as the text.
fn fill(accounts: &Accounts, files: &[&str]) {
    for file in files {
        accounts.put(file, Some(file));
    }
}

fn text(accounts: &Accounts, path: &str) -> Option<String> {
    accounts.there().get(path).cloned().flatten()
}

#[tokio::test]
async fn google_shows_only_what_was_in_this_location() {
    let accounts = Accounts::start().unwrap();
    fill(&accounts, &["/Work/Trip/a's.txt", "/Work/Trip/b.txt", "/Work/c.txt", "/Other/d.txt", "/Workshop/e.txt"]);
    for path in ["/Work/Trip/a's.txt", "/Work/Trip", "/Work/c.txt"] {
        accounts.throw_away(path);
    }
    let outside = ["/Other/d.txt", "/Workshop"].map(|path| accounts.throw_away(path));
    let storage = drive(&accounts, Provider::GoogleDrive, "Work");
    let trash = storage.trash().await.unwrap_or_else(|error| panic!("{error}, {:?}", accounts.asked()));
    // What is only in there because its folder is comes back with the folder.
    let wanted = [("c.txt", "/", Some(11)), ("a's.txt", "/Trip", Some(18)), ("Trip", "/", None)];
    assert_eq!(shown(&trash), wanted);
    assert!(!trash.more && trash.items.iter().all(|item| item.deleted.is_none()));
    let before = accounts.there();
    for id in outside.iter().map(String::as_str).chain(["made up", "..", "a/b", ""]) {
        assert_eq!(storage.recover(id).await, Err(Error::Absent), "{id}");
    }
    assert_eq!(storage.recover(&id(&trash, "a's.txt")).await, Err(Error::NoFolder));
    assert_eq!(accounts.there(), before);

    assert_eq!(storage.recover(&id(&trash, "Trip")).await.as_deref(), Ok("/Trip"));
    assert_eq!(text(&accounts, "/Work/Trip/b.txt").as_deref(), Some("/Work/Trip/b.txt"));
    assert_eq!(text(&accounts, "/Work/Trip/a's.txt"), None, "it was deleted before");
    assert_eq!(storage.recover(&id(&trash, "a's.txt")).await.as_deref(), Ok("/Trip/a's.txt"));
    assert_eq!(text(&accounts, "/Work/Trip/a's.txt").as_deref(), Some("/Work/Trip/a's.txt"));
    assert_eq!(storage.recover(&id(&trash, "a's.txt")).await, Err(Error::Absent), "it is back already");
}

/// Google takes the same name twice, and then only one of the two could be seen.
#[tokio::test]
async fn google_gets_no_second_file_with_the_same_name() {
    let accounts = Accounts::start().unwrap();
    fill(&accounts, &["/Plan.txt"]);
    accounts.throw_away("/Plan.txt");
    accounts.put("/Plan.txt", Some("a new one"));
    let storage = drive(&accounts, Provider::GoogleDrive, "");
    let trash = storage.trash().await.unwrap();
    assert_eq!(storage.recover(&trash.items[0].id).await, Err(Error::Exists));
    assert_eq!(text(&accounts, "/Plan.txt").as_deref(), Some("a new one"));
    assert_eq!(storage.trash().await.unwrap(), trash);
}

#[tokio::test]
async fn what_belongs_to_somebody_else_at_google_is_not_shown() {
    let accounts = Accounts::start().unwrap();
    fill(&accounts, &["/a.txt", "/b.txt", "/c.txt"]);
    let (theirs, elsewhere) = (accounts.throw_away("/a.txt"), accounts.throw_away("/b.txt"));
    accounts.give_away(&theirs, false);
    accounts.give_away(&elsewhere, true);
    let storage = drive(&accounts, Provider::GoogleDrive, "");
    assert_eq!(storage.trash().await, Ok(Trash::default()));
    for id in [theirs, elsewhere] {
        assert_eq!(storage.recover(&id).await, Err(Error::Absent));
    }
}

#[tokio::test]
async fn an_answer_that_makes_no_sense_is_no_empty_trash_of_google() {
    let accounts = Accounts::start().unwrap();
    fill(&accounts, &["/a.txt", "/b.txt"]);
    accounts.throw_away("/a.txt");
    for answer in ["", "<html></html>", "{}", r#"{"files": null}"#, r#"{"files": [{}]}"#, r#"{"files": [{"id": "1"}]}"#]
    {
        accounts.answer_once(LIST, 200, answer);
        let found = drive(&accounts, Provider::GoogleDrive, "").trash().await;
        assert!(matches!(found, Err(Error::Unreachable(_))), "{answer}: {found:?}");
    }
    let storage = drive(&accounts, Provider::GoogleDrive, "");
    assert_eq!(shown(&storage.trash().await.unwrap()), [("a.txt", "/", Some(6))]);
}

/// Both of them: what Mountli deletes is in the trash, and after it came back, it can be seen at once.
#[tokio::test]
async fn what_mountli_has_deleted_comes_back() {
    for provider in [Provider::GoogleDrive, Provider::Dropbox] {
        let accounts = Accounts::start().unwrap();
        fill(&accounts, &["/Work/a.txt", "/Work/Trip/b.txt", "/Work/Trip/c.txt", "/Work/stays.txt"]);
        let storage = drive(&accounts, provider, "Work");
        storage.delete_file("/a.txt", None).await.unwrap();
        let away = format!("/{}", storage.away("Trip"));
        storage.rename("/Trip", &away, true).await.unwrap();
        storage.delete_folder(&away).await.unwrap();
        let trash = storage.trash().await.unwrap();
        let mut found: Vec<_> = shown(&trash).into_iter().map(|(name, place, _)| (name, place)).collect();
        found.sort();
        let files = [("a.txt", "/"), ("b.txt", "/Trip"), ("c.txt", "/Trip")];
        let wanted = if provider == Provider::Dropbox { &files[..] } else { &[("Trip", "/"), ("a.txt", "/")] };
        assert_eq!(found, wanted, "{provider:?}");
        for (name, place) in found {
            let path = storage.recover(&id(&trash, name)).await;
            let path = path.unwrap_or_else(|error| panic!("{provider:?} {name}: {error}, {:?}", accounts.asked()));
            assert_eq!(path, format!("{}/{name}", place.trim_end_matches('/')), "{provider:?}");
            let names: Vec<_> = storage.list(place).await.unwrap().into_iter().map(|entry| entry.name).collect();
            assert!(names.contains(&name.to_owned()), "{provider:?} {name}: {names:?}");
        }
        for file in ["/Work/a.txt", "/Work/Trip/b.txt", "/Work/Trip/c.txt", "/Work/stays.txt"] {
            assert_eq!(text(&accounts, file).as_deref(), Some(file), "{provider:?}");
        }
        assert_eq!(storage.trash().await, Ok(Trash::default()), "{provider:?}");
    }
}

#[tokio::test]
async fn dropbox_shows_the_files_that_are_gone_from_this_location() {
    let accounts = Accounts::start().unwrap();
    let files =
        ["/Work/Trip/a.txt", "/Work/Trip/b.txt", "/Work/Empty/c.txt", "/Work/old.txt", "/Other/d.txt", "/Workshop"];
    fill(&accounts, &files);
    for path in ["/Work/Trip/a.txt", "/Work/Trip", "/Other/d.txt", "/Workshop"] {
        accounts.throw_away(path);
    }
    // Upper and lower case is the same there.
    let storage = drive(&accounts, Provider::Dropbox, "work");
    // Something that has only moved is not gone.
    storage.rename("/old.txt", "/new.txt", false).await.unwrap();
    let trash = storage.trash().await.unwrap_or_else(|error| panic!("{error}, {:?}", accounts.asked()));
    let mut found = shown(&trash);
    found.sort();
    assert_eq!(found, [("a.txt", "/Trip", Some(16)), ("b.txt", "/Trip", Some(16))]);
    assert!(trash.items.iter().all(|item| item.deleted.is_some() && !item.folder));

    // The folder is gone, so there is a new one.
    let path = storage.recover(&id(&trash, "b.txt")).await;
    assert_eq!(path.as_deref(), Ok("/Trip/b.txt"), "{:?}", accounts.asked());
    assert_eq!(text(&accounts, "/Work/Trip/b.txt").as_deref(), Some("/Work/Trip/b.txt"));
    assert_eq!(text(&accounts, "/Work/Trip/a.txt"), None);
    for other in ["/new.txt", "/Empty", "/Empty/made up.txt", "../Other/d.txt", "/../Other/d.txt", ""] {
        assert!(storage.recover(other).await.is_err(), "{other}");
    }
    assert_eq!(text(&accounts, "/Other/d.txt"), None);
}

/// Dropbox puts the old file on top of the new one.
#[tokio::test]
async fn dropbox_replaces_nothing() {
    let accounts = Accounts::start().unwrap();
    fill(&accounts, &["/Work/Plan.txt", "/stays.txt"]);
    let storage = drive(&accounts, Provider::Dropbox, "Work");
    accounts.throw_away("/Work/Plan.txt");
    let trash = storage.trash().await.unwrap();
    let id = id(&trash, "Plan.txt");
    accounts.put("/Work/plan.TXT", Some("a new one"));
    assert_eq!(storage.recover(&id).await, Err(Error::Exists));
    assert_eq!(text(&accounts, "/Work/plan.TXT").as_deref(), Some("a new one"));
    // Nobody makes a new folder for the whole location in silence.
    accounts.throw_away("/Work/plan.TXT");
    accounts.throw_away("/Work");
    assert_eq!(storage.recover(&id).await, Err(Error::NoFolder));
    assert_eq!(accounts.there().len(), 1, "{:?}", accounts.there());
}

#[tokio::test]
async fn an_answer_that_makes_no_sense_is_no_empty_trash_of_dropbox() {
    let accounts = Accounts::start().unwrap();
    fill(&accounts, &["/a.txt", "/b.txt"]);
    accounts.throw_away("/a.txt");
    let (list, versions) = ("/2/files/list_folder", "/2/files/list_revisions");
    for (call, answer) in [
        (list, ""),
        (list, "<html></html>"),
        (list, "{}"),
        (list, r#"{"entries": []}"#),
        (list, r#"{"entries": [{"path_lower": "/a.txt"}], "has_more": false}"#),
        (versions, "{}"),
        (versions, r#"{"is_deleted": true, "server_deleted": "2026-12-31T12:00:00Z"}"#),
        (versions, r#"{"is_deleted": true, "server_deleted": "2026-12-31T12:00:00Z", "entries": [{}]}"#),
    ] {
        accounts.answer_once(call, 200, answer);
        let found = drive(&accounts, Provider::Dropbox, "").trash().await;
        assert!(matches!(found, Err(Error::Unreachable(_))), "{call} {answer}: {found:?}");
    }
    let storage = drive(&accounts, Provider::Dropbox, "");
    assert_eq!(shown(&storage.trash().await.unwrap()), [("a.txt", "/", Some(6))]);
}

/// Of a hundred files, the imitation tells three at once.
#[tokio::test]
async fn a_trash_has_many_pages() {
    let names: Vec<_> = (100..120).map(|number| format!("/{number}.txt")).collect();
    for provider in [Provider::GoogleDrive, Provider::Dropbox] {
        let accounts = Accounts::start().unwrap();
        for name in &names {
            accounts.put(name, Some(name));
            accounts.throw_away(name);
        }
        accounts.put("/stays.txt", Some("stays"));
        let trash = drive(&accounts, provider, "").trash().await.unwrap();
        let found: Vec<_> = trash.items.iter().map(|item| format!("/{}", item.name)).collect();
        assert_eq!(found, names.iter().rev().cloned().collect::<Vec<_>>(), "{provider:?}");
        assert!(!trash.more);
    }
}

/// Only what is asked for, and not one thing more.
#[tokio::test]
async fn the_rest_stays_in_the_trash() {
    for provider in [Provider::GoogleDrive, Provider::Dropbox] {
        let accounts = Accounts::start().unwrap();
        fill(&accounts, &["/a.txt", "/b.txt", "/c.txt"]);
        for file in ["/a.txt", "/b.txt"] {
            accounts.throw_away(file);
        }
        let storage = drive(&accounts, provider, "");
        let trash = storage.trash().await.unwrap();
        storage.recover(&id(&trash, "a.txt")).await.unwrap();
        assert_eq!(shown(&storage.trash().await.unwrap()), [("b.txt", "/", Some(6))], "{provider:?}");
        assert_eq!((accounts.count(), accounts.there().len()), (3, 2), "{provider:?}");
    }
}
