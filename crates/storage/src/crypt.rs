//! A folder that `rclone crypt` can open as well. Like `vault.rs`, this sits on top of any storage and looks like a
//! storage itself.
//!
//! The folders on the server are the same as here, only with other names. Nothing in them says how they are encrypted,
//! or whether a password is the right one. Only something that was encrypted with it can tell.

mod content;
mod keys;
mod names;

use std::{
    collections::VecDeque,
    ops::Range,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

use bytes::{Bytes, BytesMut};
use futures_util::{FutureExt, StreamExt, future::BoxFuture, stream};
use zeroize::Zeroizing;

use self::{
    content::{FileKey, SHAPE},
    keys::Key,
    names::{Found, Names, Way},
};
use crate::{
    Entry, Error, Expect, Guard, MOST, Mark, Pieces, Progress, Result, Secrets, Source, Space, Storage, Target, VAULT,
    VAULT_KEY, VAULT_SALT, Version, Watch,
    sealed::{Contents, Format, Shape, apart, split},
};

/// Nobody has so many folders in each other. A link that leads back has no end.
const DEEPEST: usize = 1000;
/// Questions at the same time.
const MANY: usize = 8;
/// Nobody waits longer for a proof of the password than it takes to look into this many folders and files.
const MOST_FOLDERS: usize = 10;
const MOST_FILES: usize = 3;
/// What systems put into every folder. It belongs to nobody.
const OF_A_SYSTEM: [&str; 5] = [".DS_Store", ".localized", ".directory", "Thumbs.db", "desktop.ini"];

pub struct Crypt {
    inner: Storage,
    way: Way,
    password: Zeroizing<String>,
    second: Zeroizing<String>,
    /// If it is known already, nobody needs the passwords.
    key: Zeroizing<String>,
    opened: tokio::sync::Mutex<Option<Arc<Open>>>,
    /// Whether something was there that only this password opens.
    proven: AtomicBool,
    contents: Contents<Open>,
}

struct Open {
    key: Key,
    names: Names,
}

/// What a look at the folder says about the password.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Proof {
    Right,
    Wrong,
    /// There is something, and none of it is encrypted in this way.
    Foreign,
    /// There is nothing that could tell.
    Nothing,
}

/// What was found in a folder.
#[derive(Default)]
struct Seen {
    /// With the sizes on the server.
    shown: Vec<Entry>,
    /// Names that only this password opens.
    fits: usize,
    /// Encrypted names that it does not open.
    locked: usize,
    foreign: usize,
}

impl Seen {
    /// One name in some millions looks readable with any password. That must not open a big folder.
    fn proves(&self) -> bool {
        self.fits > self.locked / 100
    }
}

impl Format for Open {
    type Key = FileKey;

    fn shape(&self) -> Shape {
        SHAPE
    }

    fn key(&self, header: &[u8]) -> Result<FileKey> {
        FileKey::open(&self.key, header)
    }

    fn open(key: &FileKey, number: u64, piece: BytesMut) -> Result<Bytes> {
        key.read(number, piece)
    }
}

fn of_a_system(entry: &Entry) -> bool {
    !entry.folder && (OF_A_SYSTEM.contains(&entry.name.as_str()) || entry.name.starts_with("._"))
}

impl Open {
    fn sort(&self, entries: Vec<Entry>) -> Seen {
        let mut seen = Seen::default();
        for entry in entries {
            match self.names.open(&entry.name, entry.folder) {
                Found::Name(name) => {
                    seen.fits += usize::from(self.names.prove(entry.folder));
                    seen.shown.push(Entry { name, ..entry });
                }
                Found::Odd => {
                    seen.fits += usize::from(self.names.prove(entry.folder));
                    seen.foreign += 1;
                }
                Found::Locked => seen.locked += 1,
                Found::Foreign if of_a_system(&entry) => {}
                Found::Foreign => seen.foreign += 1,
            }
        }
        seen
    }
}

impl std::fmt::Debug for Crypt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Crypt")
    }
}

/// What the storage above asks for. The storage below is of the same type, so the compiler needs an end somewhere.
impl Crypt {
    pub fn new(inner: Storage, target: &Target, secrets: &Secrets) -> Result<Self> {
        Ok(Self {
            contents: Contents::new(inner.clone()),
            inner,
            way: Way::of(target)?,
            password: Zeroizing::new(secrets.get(VAULT).to_owned()),
            second: Zeroizing::new(secrets.get(VAULT_SALT).to_owned()),
            key: Zeroizing::new(secrets.get(VAULT_KEY).to_owned()),
            opened: tokio::sync::Mutex::default(),
            proven: AtomicBool::new(false),
        })
    }

    pub fn guard(&self) -> Guard {
        self.inner.guard()
    }

    pub fn moves_folders(&self) -> bool {
        self.inner.moves_folders()
    }

    /// Whether the password is right for sure. After a look at the top folder, only an empty one leaves that open.
    pub fn proven(&self) -> bool {
        self.proven.load(Ordering::Relaxed)
    }

    pub fn list<'a>(&'a self, folder: &'a str) -> BoxFuture<'a, Result<Vec<Entry>>> {
        self.list_folder(folder).boxed()
    }

    pub fn look<'a>(&'a self, path: &'a str, folder: bool) -> BoxFuture<'a, Result<Entry>> {
        async move {
            let open = self.opened().await?;
            let about = self.inner.look(&open.names.path(path, folder), folder).await?;
            let name = split(path).map_or("", |(_, name)| name).to_owned();
            let size = if folder { about.size } else { SHAPE.shown(about.size) };
            Ok(Entry { name, size, ..about })
        }
        .boxed()
    }

    /// The size saves a question, if somebody knows it.
    pub fn stream<'a>(
        &'a self,
        file: &'a str,
        range: Range<u64>,
        mark: Option<&'a Mark>,
        size: Option<u64>,
    ) -> BoxFuture<'a, Result<Pieces>> {
        async move {
            let open = self.opened().await?;
            self.contents.read(&open, &open.names.path(file, false), range, mark, size).await
        }
        .boxed()
    }

    pub fn versions<'a>(&'a self, file: &'a str) -> BoxFuture<'a, Result<Vec<Version>>> {
        async move {
            let open = self.opened().await?;
            self.contents.versions(&open, &open.names.path(file, false)).await
        }
        .boxed()
    }

    pub fn version<'a>(&'a self, file: &'a str, version: &'a Version) -> BoxFuture<'a, Result<Pieces>> {
        async move {
            let open = self.opened().await?;
            self.contents.version(&open, &open.names.path(file, false), version).await
        }
        .boxed()
    }

    pub fn replace<'a>(
        &'a self,
        file: &'a str,
        expect: &'a Expect,
        source: &'a Source,
        progress: &'a Progress,
    ) -> BoxFuture<'a, Result<Entry>> {
        self.write(file, expect, source, progress).boxed()
    }

    pub fn rename<'a>(&'a self, from: &'a str, to: &'a str, folder: bool) -> BoxFuture<'a, Result<()>> {
        async move {
            let open = self.opened().await?;
            self.free(&open, to, folder).await?;
            let (from, to) = (open.names.path(from, folder), open.names.path(to, folder));
            let moved = self.inner.rename(&from, &to, folder).await;
            self.contents.forget(&from);
            self.contents.forget(&to);
            moved
        }
        .boxed()
    }

    pub fn delete_file<'a>(&'a self, file: &'a str, mark: Option<&'a Mark>) -> BoxFuture<'a, Result<()>> {
        async move {
            let open = self.opened().await?;
            let file = open.names.path(file, false);
            self.contents.forget(&file);
            self.inner.delete_file(&file, mark).await
        }
        .boxed()
    }

    pub fn removable<'a>(&'a self, folder: &'a str) -> BoxFuture<'a, Result<()>> {
        async move { self.inner.removable(&self.opened().await?.names.path(folder, true)).await }.boxed()
    }

    pub fn delete_folder<'a>(&'a self, folder: &'a str) -> BoxFuture<'a, Result<()>> {
        self.remove_folder(folder).boxed()
    }

    pub fn create_folder<'a>(&'a self, folder: &'a str) -> BoxFuture<'a, Result<()>> {
        async move {
            let open = self.opened().await?;
            if split(folder).is_some() {
                self.free(&open, folder, true).await?;
            }
            self.inner.create_folder(&open.names.path(folder, true)).await
        }
        .boxed()
    }

    pub fn create(&self) -> BoxFuture<'_, Result<()>> {
        self.begin().boxed()
    }

    pub fn space(&self) -> BoxFuture<'_, Result<Option<Space>>> {
        self.inner.space().boxed()
    }

    /// The names that the server would say are encrypted.
    pub async fn watch(&self) -> Result<Option<Watch>> {
        Ok(self.inner.watch().await?.map(Watch::hidden))
    }

    pub fn sweep(&self) -> BoxFuture<'_, ()> {
        self.inner.sweep().boxed()
    }
}

/// Whether the password is the right one.
impl Crypt {
    async fn keys(&self) -> Result<Arc<Open>> {
        let mut opened = self.opened.lock().await;
        if let Some(open) = &*opened {
            return Ok(open.clone());
        }
        let key = if !self.key.is_empty() {
            Key::read(&self.key)?
        } else if self.password.is_empty() {
            return Err(Error::Password);
        } else {
            let (password, second) = (self.password.clone(), self.second.clone());
            apart(move || Key::stretch(&password, &second)).await?
        };
        let open = Arc::new(Open { names: Names::new(&key, self.way.clone()), key });
        *opened = Some(open.clone());
        Ok(open)
    }

    /// What [`VAULT_KEY`] is for.
    pub async fn key(&self) -> Result<String> {
        Ok(self.opened().await?.key.written())
    }

    /// Nothing is written and nothing is called absent with a password that is known to be wrong. As long as there is
    /// nothing that could tell, this looks again each time.
    async fn opened(&self) -> Result<Arc<Open>> {
        let open = self.keys().await?;
        if !self.proven() {
            match self.prove(&open).await? {
                Proof::Right | Proof::Nothing => {}
                Proof::Wrong => return Err(Error::Password),
                Proof::Foreign => return Err(foreign()),
            }
        }
        Ok(open)
    }

    /// Looks for something that only the right password opens. Encrypted names are enough, and there are some in the
    /// top folder unless it is empty. Otherwise the start of a file has to tell, and it may be further down.
    async fn prove(&self, open: &Open) -> Result<Proof> {
        let (mut wrong, mut foreign) = (false, false);
        let (mut folders, mut files) = (VecDeque::from([String::new()]), 0);
        for _ in 0..MOST_FOLDERS {
            let Some(folder) = folders.pop_front() else { break };
            let entries = match self.inner.list(&open.names.path(&folder, true)).await {
                Err(Error::Absent) => continue,
                entries => entries?,
            };
            let seen = open.sort(entries);
            if seen.proves() {
                self.proven.store(true, Ordering::Relaxed);
                return Ok(Proof::Right);
            }
            wrong |= seen.locked > 0;
            foreign |= seen.foreign > 0;
            for entry in seen.shown {
                let path = format!("{folder}/{}", entry.name);
                if entry.folder {
                    folders.push_back(path);
                } else if files < MOST_FILES && !of_a_system(&entry) {
                    files += 1;
                    match self.try_file(open, &path, entry.size).await? {
                        Proof::Right => {
                            self.proven.store(true, Ordering::Relaxed);
                            return Ok(Proof::Right);
                        }
                        Proof::Wrong => wrong = true,
                        Proof::Foreign => foreign = true,
                        Proof::Nothing => {}
                    }
                }
            }
        }
        Ok(match (wrong, foreign) {
            (true, _) => Proof::Wrong,
            (false, true) if folders.is_empty() => Proof::Foreign,
            _ => Proof::Nothing,
        })
    }

    /// The same for the start of a single file, which has this size on the server.
    async fn try_file(&self, open: &Open, path: &str, size: u64) -> Result<Proof> {
        if SHAPE.plain(size).is_none() {
            return Ok(Proof::Foreign);
        }
        let file = open.names.path(path, false);
        let start = async {
            let mut start = BytesMut::new();
            let mut pieces = self.inner.stream(&file, 0..size.min(SHAPE.header + SHAPE.whole()), None).await?;
            while let Some(piece) = pieces.next().await {
                start.extend_from_slice(&piece?);
            }
            Ok(start)
        };
        let mut start = match start.await {
            Ok(start) => start,
            // Somebody has changed it since the listing.
            Err(Error::Absent | Error::Changed) => return Ok(Proof::Nothing),
            Err(error) => return Err(error),
        };
        let header = start.split_to(start.len().min(SHAPE.header as usize));
        let Ok(key) = FileKey::open(&open.key, &header) else { return Ok(Proof::Foreign) };
        Ok(match key.read(0, start) {
            Ok(_) => Proof::Right,
            // An empty file has no content that could tell.
            Err(_) if size == SHAPE.header => Proof::Nothing,
            Err(_) => Proof::Wrong,
        })
    }

    /// The first thing in an empty folder will be encrypted. Nothing else marks such a folder, so all that is to do
    /// here is to make sure that it is there and empty.
    async fn begin(&self) -> Result<()> {
        let open = self.keys().await?;
        match self.prove(&open).await? {
            Proof::Nothing => {}
            Proof::Right => return Err(Error::Exists),
            Proof::Wrong => return Err(Error::Password),
            Proof::Foreign => return Err(Error::NoVault { empty: false }),
        }
        match self.inner.look("/", true).await {
            Ok(_) => Ok(()),
            Err(Error::Absent) => self.inner.create_folder("/").await,
            Err(error) => Err(error),
        }
    }
}

fn foreign() -> Error {
    Error::Vault("nothing in it is encrypted in this way. Look up how rclone encrypts the names".to_owned())
}

/// Looking and changing.
impl Crypt {
    async fn list_folder(&self, folder: &str) -> Result<Vec<Entry>> {
        let open = self.keys().await?;
        let entries = self.inner.list(&open.names.path(folder, true)).await?;
        let empty = entries.is_empty();
        let seen = open.sort(entries);
        if seen.proves() {
            self.proven.store(true, Ordering::Relaxed);
        } else if !empty && !self.proven() {
            self.opened().await?;
        }
        // Everything in here was encrypted with another password. That must not look like an empty folder.
        if seen.fits == 0 && seen.locked > 0 && seen.shown.is_empty() {
            return Err(if self.proven() { Error::Damaged } else { Error::Password });
        }
        let hidden = seen.locked + seen.foreign;
        if hidden > 0 {
            tracing::debug!("{hidden} entries of an encrypted folder cannot be shown");
        }
        let size = |entry: &Entry| if entry.folder { entry.size } else { SHAPE.shown(entry.size) };
        Ok(seen.shown.into_iter().map(|entry| Entry { size: size(&entry), ..entry }).collect())
    }

    /// For a new name: it has to fit, and nothing of the other kind may have it. Where a file and a folder with the same
    /// name have different ones on the server, the storage below does not notice.
    async fn free(&self, open: &Open, path: &str, folder: bool) -> Result<()> {
        let (_, name) = split(path).ok_or_else(|| Error::Refused("this needs a name".to_owned()))?;
        open.names.fits(name, folder)?;
        let other = open.names.path(path, !folder);
        if other == open.names.path(path, folder) {
            return Ok(());
        }
        match self.inner.look(&other, !folder).await {
            Ok(_) => Err(Error::Exists),
            Err(Error::Absent) => Ok(()),
            Err(error) => Err(error),
        }
    }

    async fn write(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<Entry> {
        let open = self.opened().await?;
        let (_, name) = split(file).ok_or_else(|| Error::Refused("a file needs a name".to_owned()))?;
        if *expect == Expect::Absent {
            self.free(&open, file, false).await?;
        }
        let path = open.names.path(file, false);
        let sealed = {
            let source = source.clone();
            let size = SHAPE.sealed(source.size());
            apart(move || source.rewritten(size, |plain, write| content::seal_all(&open.key, plain, write))).await?
        };
        let written = self.inner.replace(&path, expect, &sealed, progress).await;
        self.contents.forget(&path);
        Ok(Entry { name: name.to_owned(), size: source.size(), ..written? })
    }

    /// Looks at everything before anything is deleted. What cannot be shown was never decided about.
    async fn remove_folder(&self, folder: &str) -> Result<()> {
        let open = self.opened().await?;
        if split(folder).is_none() {
            return Err(Error::Refused("the top folder cannot be deleted".to_owned()));
        }
        let top = open.names.path(folder, true);
        let mut folders = vec![top.clone()];
        let mut deep = 0;
        while !folders.is_empty() {
            deep += 1;
            if deep > DEEPEST || folders.len() > MOST {
                return Err(Error::Refused("the folders in it have no end".to_owned()));
            }
            let asks = folders.iter().map(|folder| self.inner.list(folder));
            let answers: Vec<_> = stream::iter(asks.collect::<Vec<_>>()).buffered(MANY).collect().await;
            let mut next = Vec::new();
            for (folder, answer) in folders.iter().zip(answers) {
                let entries = match answer {
                    Err(Error::Absent) if *folder != top => continue,
                    answer => answer?,
                };
                let inside = entries.iter().filter(|entry| entry.folder);
                next.extend(inside.map(|entry| format!("{folder}/{}", entry.name)));
                let seen = open.sort(entries);
                if seen.locked + seen.foreign > 0 {
                    tracing::warn!("an encrypted folder stays, because something in it cannot be shown");
                    return Err(Error::Changed);
                }
            }
            folders = next;
        }
        self.inner.delete_folder(&top).await
    }
}
