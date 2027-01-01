//! Dropbox, Google Drive and OneDrive, imitated.
#![allow(clippy::unwrap_used)]

use futures_util::TryStreamExt;
use mountli_storage::{
    Error, Expect, Guard, Progress, Provider, Result, Secrets, Source, Storage, Target,
    oauth::{Access, Service},
};
use mountli_testserver::{
    accounts::Accounts,
    drives::{DEEP, FOLDER},
};

fn storage(accounts: &Accounts, provider: Provider, folder: &str) -> Storage {
    let mut service = Service::of(provider).unwrap();
    service.keys = format!("{}/keys", accounts.address());
    service.files = Some(accounts.address());
    let mut secrets = Secrets::default();
    secrets.0.insert("refresh".to_owned(), accounts.sign_in());
    let target = Target::new(provider, &[("client", "mountli"), ("folder", folder)]);
    assert!(target.keeps_versions());
    Storage::with(&target, &secrets, &Access { service: Some(service), ..Access::default() }).unwrap()
}

#[tokio::test]
async fn earlier_versions_are_found_by_every_name() {
    for provider in [Provider::OneDrive, Provider::Dropbox, Provider::GoogleDrive] {
        for (folder, file) in
            [("", "/Letter.txt".to_owned()), ("", format!("/{FOLDER}/{DEEP}")), (FOLDER, DEEP.to_owned())]
        {
            let accounts = Accounts::start().unwrap();
            let storage = storage(&accounts, provider, folder);
            let found = storage.versions(&file).await;
            let found = found.unwrap_or_else(|error| panic!("{provider:?} {file}: {error}, {:?}", accounts.asked()));
            // The one from now is not an earlier one.
            assert_eq!(found.iter().map(|version| version.size).collect::<Vec<_>>(), [21], "{provider:?} {file}");
            assert!(found[0].modified.is_some());

            let pieces = storage.version(&file, &found[0]).await;
            let pieces = pieces.unwrap_or_else(|error| panic!("{provider:?}: {error}, {:?}", accounts.asked()));
            let content: Vec<_> = pieces.try_collect().await.unwrap();
            assert_eq!(content.concat(), b"The very first letter", "{provider:?} {file}");

            assert_eq!(storage.versions("/Gone.txt").await, Err(Error::Absent), "{provider:?}");
            let now = storage.look(&file, false).await.unwrap();
            let source = Source::bytes("A new one");
            let sent = storage.replace(&file, &Expect::Same(now.mark.unwrap()), &source, &Progress::default()).await;
            sent.unwrap_or_else(|error| panic!("{provider:?} {file}: {error}, {:?}", accounts.asked()));
            assert_eq!(accounts.letter().last().unwrap(), "A new one", "{provider:?} {file}");
            let sizes: Vec<_> = storage.versions(&file).await.unwrap().iter().map(|version| version.size).collect();
            assert_eq!(sizes, [5, 21], "the newest first: {provider:?}");
            // A key that was taken back is replaced here as well.
            accounts.end_key();
            assert_eq!(storage.versions(&file).await.unwrap()[1..], found, "{provider:?}");
        }
    }
}

async fn read(storage: &Storage, file: &str) -> Result<Vec<u8>> {
    let now = storage.look(file, false).await?;
    Ok(storage.open(file, now.size, now.mark).read(0..now.size).await?.to_vec())
}

#[tokio::test]
async fn dropbox_has_files_with_every_name() {
    let accounts = Accounts::start().unwrap();
    let storage = storage(&accounts, Provider::Dropbox, FOLDER);
    assert_eq!(read(&storage, DEEP).await.unwrap(), b"Hello");
    let now = storage.look(DEEP, false).await.unwrap();
    let part = storage.stream(DEEP, 1..4, now.mark.as_ref()).await.unwrap();
    assert_eq!(part.try_collect::<Vec<_>>().await.unwrap().concat(), b"ell");
    // The file is shorter than somebody thinks.
    for range in [3..9, 7..9] {
        let part = storage.stream(DEEP, range.clone(), None).await;
        let part = match part {
            Ok(part) => part.try_collect::<Vec<_>>().await.map(|_| ()),
            Err(error) => Err(error),
        };
        assert_eq!(part, Err(Error::Changed), "{range:?}");
    }
}

#[tokio::test]
async fn dropbox_never_replaces_what_nobody_has_seen() {
    let accounts = Accounts::start().unwrap();
    let storage = storage(&accounts, Provider::Dropbox, "");
    assert_eq!(storage.guard(), Guard::Server);
    let file = "/Letter.txt";
    let save = async |expect: &Expect| {
        storage.replace(file, expect, &Source::bytes("Mine"), &Progress::default()).await.map(|entry| entry.size)
    };
    let now = Expect::Same(storage.look(file, false).await.unwrap().mark.unwrap());
    assert_eq!(save(&Expect::Absent).await, Err(Error::Exists));
    // Somebody saves after the look and before the upload.
    accounts.be_faster("Theirs");
    assert_eq!(save(&now).await, Err(Error::Changed));
    assert_eq!(accounts.letter().last().unwrap(), "Theirs");
    // By now, a look is enough.
    assert_eq!(save(&now).await, Err(Error::Changed));
    let now = Expect::Same(storage.look(file, false).await.unwrap().mark.unwrap());
    assert_eq!(save(&now).await, Ok(4));
    assert_eq!(accounts.letter().last().unwrap(), "Mine");
}

#[tokio::test]
async fn a_big_file_arrives_in_pieces() {
    for provider in [Provider::Dropbox, Provider::OneDrive, Provider::GoogleDrive] {
        let accounts = Accounts::start().unwrap();
        let storage = storage(&accounts, provider, "");
        let mut big = "0123456789abcdef".repeat((70 << 20) / 16);
        // The size of one step for OneDrive, one byte more, and something in between.
        for more in ["", "1", "the end"] {
            big.push_str(more);
            let now = Expect::Same(storage.look("/Letter.txt", false).await.unwrap().mark.unwrap());
            let (source, progress) = (Source::bytes(big.clone()), Progress::default());
            let sent = storage.replace("/Letter.txt", &now, &source, &progress).await;
            let sent = sent.unwrap_or_else(|error| panic!("{provider:?}: {error}, {:?}", accounts.asked()));
            assert_eq!(sent.size, big.len() as u64, "{provider:?}");
            assert!(accounts.letter().last() == Some(&big), "{provider:?}");
            assert_eq!(progress.bytes(), big.len() as u64, "{provider:?}");
            assert_eq!(storage.look("/Letter.txt", false).await.unwrap().mark, sent.mark, "{provider:?}");
        }
    }
}

#[tokio::test]
async fn somebody_saves_while_a_big_file_is_on_its_way() {
    for provider in [Provider::Dropbox, Provider::OneDrive, Provider::GoogleDrive] {
        let accounts = Accounts::start().unwrap();
        let storage = storage(&accounts, provider, "");
        let now = Expect::Same(storage.look("/Letter.txt", false).await.unwrap().mark.unwrap());
        let big = Source::bytes("0123456789abcdef".repeat((40 << 20) / 16));
        accounts.be_faster("Theirs");
        let sent = storage.replace("/Letter.txt", &now, &big, &Progress::default()).await;
        assert_eq!(sent.map(|entry| entry.size), Err(Error::Changed), "{provider:?}");
        assert_eq!(accounts.letter().last().unwrap(), "Theirs", "{provider:?}");
        assert!(!accounts.unfinished(), "{provider:?}");
        let sent = storage.replace("/Letter.txt", &Expect::Absent, &big, &Progress::default()).await;
        assert_eq!(sent.map(|entry| entry.size), Err(Error::Exists), "{provider:?}");
    }
}

#[tokio::test]
async fn a_forgotten_upload_says_nothing_about_the_file() {
    for (provider, size) in [
        (Provider::Dropbox, 40 << 20),
        (Provider::Dropbox, 70 << 20),
        (Provider::OneDrive, 40 << 20),
        (Provider::GoogleDrive, 40 << 20),
    ] {
        let accounts = Accounts::start().unwrap();
        let place = storage(&accounts, provider, "");
        let now = Expect::Same(place.look("/Letter.txt", false).await.unwrap().mark.unwrap());
        let big = Source::bytes("0123456789abcdef".repeat(size / 16));
        accounts.forget_upload();
        let sent = place.replace("/Letter.txt", &now, &big, &Progress::default()).await;
        assert!(matches!(sent, Err(Error::Unreachable(_))), "{provider:?} {size}: {sent:?}");
        // It is still the same file. The next attempt is fine, and would wait for a moment without a new connection.
        let storage = storage(&accounts, provider, "");
        let sent = storage.replace("/Letter.txt", &now, &big, &Progress::default()).await;
        assert_eq!(sent.map(|entry| entry.size), Ok(size as u64), "{provider:?} {size}");
    }
}
