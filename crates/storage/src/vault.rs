//! A folder that Cryptomator can open as well (format 8). This sits on top of any storage and looks like a storage
//! itself, so nothing above it knows about encryption.
//!
//! On the server there is no folder inside another one. Each has an id, and its content is at a place that follows
//! from that id. The entry with its name only holds the id. So a folder moves without its content, and everybody who
//! knows an old id still finds the old place. That is why ids are asked for again before and after every change.

mod content;
mod keys;
mod names;

use std::{
    collections::{HashMap, HashSet, VecDeque},
    hash::{DefaultHasher, Hash, Hasher},
    ops::Range,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, Instant},
};

use bytes::{Bytes, BytesMut};
use futures_util::{FutureExt, StreamExt, TryStreamExt, future::BoxFuture, join, stream};
use unicode_normalization::{UnicodeNormalization, is_nfc};
use zeroize::Zeroizing;

use self::{
    content::{FileKey, PIECE},
    keys::{Config, Key},
    names::{NORMAL, Names, SHORT},
};
use crate::{
    Entry, Error, Expect, Guard, Mark, Pieces, Progress, REST, Result, Source, Space, Storage, Version, Watch, away,
};

const CONFIG: &str = "/vault.cryptomator";
const LOCKED: &str = "/masterkey.cryptomator";
/// All folders with content are in this one.
const CONTENTS: &str = "/d";
/// What is inside an entry that is a folder on the server: the id of a folder, the content of a file whose name is
/// too long, and that name.
const ID: &str = "dir.c9r";
const CONTENT: &str = "contents.c9r";
const NAME: &str = "name.c9s";
/// A copy of its own id in every folder. Only Cryptomator reads it, to repair a vault.
const COPY: &str = "dirid.c9r";

/// None of the small files of a vault is longer. Cryptomator has the same limits.
const LONGEST_CONFIG: u64 = 64 << 10;
const LONGEST_ID: u64 = 1_000;
const LONGEST_NAME: u64 = 10 << 10;
/// How long the id of a folder counts without a question, if nothing depends on it.
const TRUST: Duration = Duration::from_secs(5);
/// The same for the version of a file that is known: a wrong place cannot have it.
const ALWAYS: Duration = Duration::MAX;
/// Questions at the same time.
const MANY: usize = 8;
/// Keys of files that are being read.
const KEYS: usize = 16;
const SHORTEST_PASSWORD: usize = 8;

pub struct Vault {
    inner: Storage,
    password: Zeroizing<String>,
    opened: tokio::sync::Mutex<Opened>,
    /// Folders by their plain path.
    folders: Mutex<HashMap<String, Known>>,
    /// Long names by what stands in for them. That never changes.
    names: Mutex<HashMap<String, String>>,
    /// Whether a name that Cryptomator would write in another way is really there like this.
    odd: Mutex<HashMap<String, bool>>,
    keys: Mutex<VecDeque<(String, Mark, Arc<FileKey>)>>,
    /// What was in each folder when somebody last looked, by its id.
    looked: Mutex<HashMap<String, u64>>,
    /// Folders on their way out, until nothing of them is left.
    leaving: Mutex<Vec<Leaving>>,
    /// What was moved into a folder that is perhaps gone.
    strays: Mutex<Vec<Stray>>,
    /// Nobody finishes a deletion that is still going on.
    deleting: tokio::sync::RwLock<()>,
}

enum Opened {
    Not,
    /// Stretching a password takes long. Whoever asks again right away gets the same answer.
    Failed(Error, Instant),
    Yes(Arc<Open>),
}

struct Open {
    key: Key,
    names: Names,
    config: Config,
}

#[derive(Clone)]
struct Known {
    id: String,
    /// The id of the folder around it. In another one, the same name is another folder.
    above: String,
    seen: Instant,
}

/// Where something with a name is on the server.
#[derive(Clone, Debug)]
struct Spot {
    /// As Cryptomator writes it.
    name: String,
    entry: String,
    /// The whole name on the server, if it is too long for it.
    long: Option<String>,
}

/// A folder that is being deleted.
#[derive(Clone)]
struct Leaving {
    path: String,
    id: String,
    above: String,
    spot: Spot,
    /// Where its entry waits until its content is gone, if the server can move folders.
    away: Option<String>,
    /// Whether the server has confirmed that the entry is gone. Otherwise somebody may have moved it, and needs the
    /// content.
    gone: bool,
    /// The files that were in it when somebody decided to delete it.
    known: HashSet<u64>,
}

/// Something that was moved.
struct Stray {
    from: Spot,
    /// The id of the folder that it was in.
    above: String,
    to: Spot,
    folder: bool,
    /// The folder that it went to, and the id that this one had.
    around: String,
    id: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Nothing,
    /// Somebody stopped in the middle of creating or deleting it.
    Shell,
    File,
    Folder,
    /// A link, or something that only its owner understands.
    Strange,
}

enum Found {
    Entry(Entry),
    /// It is there, but cannot be shown: a link, or a name that is not valid.
    Hidden,
    Nothing,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn random<const SIZE: usize>() -> Result<Zeroizing<[u8; SIZE]>> {
    let mut bytes = Zeroizing::new([0; SIZE]);
    getrandom::fill(&mut *bytes).map_err(|error| Error::Here(error.to_string()))?;
    Ok(bytes)
}

/// Passwords, keys and salts from the tests of cryptolib, which is the official library.
#[cfg(test)]
fn sample(name: &str) -> String {
    let file = std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/cryptolib.json")).unwrap();
    let samples: serde_json::Value = serde_json::from_slice(&file).unwrap();
    samples[name].as_str().unwrap().to_owned()
}

#[cfg(test)]
fn sample_bytes(name: &str) -> Vec<u8> {
    data_encoding::HEXLOWER.decode(sample(name).as_bytes()).unwrap()
}

#[cfg(test)]
fn sample_key() -> Key {
    Key::from(sample_bytes("key").try_into().unwrap())
}

/// Stands for one version of one thing in a folder.
fn version(entry: &Entry) -> u64 {
    let mut hasher = DefaultHasher::new();
    (&entry.name, entry.folder, entry.mark.as_ref().map(Mark::bare)).hash(&mut hasher);
    hasher.finish()
}

/// The same number for the same things, in any order.
fn versions(entries: &[Entry]) -> u64 {
    entries.iter().map(version).fold(0, u64::wrapping_add)
}

/// For work that would keep others waiting.
async fn apart<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|error| Error::Here(error.to_string()))?
}

/// The folder around it and its name. `None` for the top.
fn split(path: &str) -> Option<(&str, &str)> {
    path.trim_end_matches('/').rsplit_once('/')
}

/// A new id for a folder or a vault, in the usual form for such ids.
fn new_id() -> Result<String> {
    let mut id = *random::<16>()?;
    id[6] = id[6] & 0x0f | 0x40;
    id[8] = id[8] & 0x3f | 0x80;
    let hex = data_encoding::HEXLOWER.encode(&id);
    Ok(format!("{}-{}-{}-{}-{}", &hex[..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..]))
}

impl Open {
    fn place(&self, id: &str) -> String {
        self.names.place(id)
    }

    fn spot(&self, folder: &str, name: &str) -> Spot {
        let sealed = self.names.seal(folder, name);
        let place = self.place(folder);
        let name = name.to_owned();
        if sealed.len() > self.config.longest {
            Spot { name, entry: format!("{place}/{}", names::shorten(&sealed)), long: Some(sealed) }
        } else {
            Spot { name, entry: format!("{place}/{sealed}"), long: None }
        }
    }

    /// The size that is shown. Something that cannot be a file must not look like an empty one.
    fn size(&self, sealed: u64) -> u64 {
        self.config.combo.plain(sealed).unwrap_or(sealed.max(1))
    }

    fn file(&self, name: &str, about: Entry) -> Entry {
        Entry { name: name.to_owned(), size: self.size(about.size), ..about }
    }
}

impl Spot {
    fn file(&self) -> String {
        if self.long.is_some() { format!("{}/{CONTENT}", self.entry) } else { self.entry.clone() }
    }

    fn id(&self) -> String {
        format!("{}/{ID}", self.entry)
    }

    /// The one file that makes this a folder or a file.
    fn heart(&self, folder: bool) -> String {
        if folder { self.id() } else { self.file() }
    }
}

impl Leaving {
    fn new(path: String, id: String, above: &str, spot: Spot) -> Self {
        Self { path, id, above: above.to_owned(), spot, away: None, gone: false, known: HashSet::new() }
    }
}

impl std::fmt::Debug for Vault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Vault")
    }
}

/// What the storage above asks for. The storage below is of the same type, so the compiler needs an end somewhere.
impl Vault {
    pub fn new(inner: Storage, password: &str) -> Self {
        Self {
            inner,
            password: Zeroizing::new(password.to_owned()),
            opened: tokio::sync::Mutex::new(Opened::Not),
            folders: Mutex::default(),
            names: Mutex::default(),
            odd: Mutex::default(),
            keys: Mutex::default(),
            looked: Mutex::default(),
            leaving: Mutex::default(),
            strays: Mutex::default(),
            deleting: tokio::sync::RwLock::default(),
        }
    }

    pub fn guard(&self) -> Guard {
        self.inner.guard()
    }

    pub fn list<'a>(&'a self, folder: &'a str) -> BoxFuture<'a, Result<Vec<Entry>>> {
        self.list_folder(folder).boxed()
    }

    pub fn look<'a>(&'a self, path: &'a str, folder: bool) -> BoxFuture<'a, Result<Entry>> {
        self.look_at(path, folder).boxed()
    }

    /// The size saves a question, if somebody knows it.
    pub fn stream<'a>(
        &'a self,
        file: &'a str,
        range: Range<u64>,
        mark: Option<&'a Mark>,
        size: Option<u64>,
    ) -> BoxFuture<'a, Result<Pieces>> {
        self.read(file, range, mark, size).boxed()
    }

    pub fn versions<'a>(&'a self, file: &'a str) -> BoxFuture<'a, Result<Vec<Version>>> {
        self.find_versions(file).boxed()
    }

    pub fn version<'a>(&'a self, file: &'a str, version: &'a Version) -> BoxFuture<'a, Result<Pieces>> {
        self.read_version(file, version).boxed()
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
        self.shift(from, to, folder).boxed()
    }

    pub fn delete_file<'a>(&'a self, file: &'a str, mark: Option<&'a Mark>) -> BoxFuture<'a, Result<()>> {
        self.remove_file(file, mark).boxed()
    }

    pub fn delete_folder<'a>(&'a self, folder: &'a str) -> BoxFuture<'a, Result<()>> {
        self.remove_folder(folder).boxed()
    }

    pub fn create_folder<'a>(&'a self, folder: &'a str) -> BoxFuture<'a, Result<()>> {
        self.add_folder(folder).boxed()
    }

    pub fn create(&self) -> BoxFuture<'_, Result<()>> {
        self.create_vault().boxed()
    }

    pub fn space(&self) -> BoxFuture<'_, Result<Option<Space>>> {
        self.inner.space().boxed()
    }

    /// The names that the server would say are encrypted.
    pub async fn watch(&self) -> Result<Option<Watch>> {
        Ok(self.inner.watch().await?.map(Watch::hidden))
    }

    pub fn sweep(&self) -> BoxFuture<'_, ()> {
        async {
            self.finish().await;
            self.inner.sweep().await;
        }
        .boxed()
    }
}

/// Opening and creating.
impl Vault {
    async fn opened(&self) -> Result<Arc<Open>> {
        let mut opened = self.opened.lock().await;
        match &*opened {
            Opened::Yes(open) => return Ok(open.clone()),
            Opened::Failed(error, time) if time.elapsed() < REST => return Err(error.clone()),
            _ => {}
        }
        let answer = self.unlock().await.map(Arc::new);
        *opened = match &answer {
            Ok(open) => Opened::Yes(open.clone()),
            Err(error) => Opened::Failed(error.clone(), Instant::now()),
        };
        answer
    }

    async fn unlock(&self) -> Result<Open> {
        let token = match self.inner.small(CONFIG, LONGEST_CONFIG).await {
            Err(Error::Absent) => return Err(self.missing().await?),
            token => token?,
        };
        keys::needs_only_a_password(&token)?;
        if self.password.is_empty() {
            return Err(Error::Password);
        }
        let locked = match self.inner.small(LOCKED, LONGEST_CONFIG).await {
            Err(Error::Absent) => return Err(Error::Vault("its master key file is missing".to_owned())),
            locked => locked?,
        };
        let password = self.password.clone();
        let key = apart(move || Key::unlock(&locked, &password)).await?;
        let config = key.config(&token)?;
        Ok(Open { names: Names::new(&key), key, config })
    }

    /// Why there is no vault.
    async fn missing(&self) -> Result<Error> {
        let found = match self.inner.list("/").await {
            Err(Error::Absent) => Vec::new(),
            found => found?,
        };
        if found.iter().any(|entry| entry.name == LOCKED[1..]) {
            let why = "it has an older format, or is not complete. Cryptomator can upgrade it";
            return Ok(Error::Vault(why.to_owned()));
        }
        let empty = match &found[..] {
            [only] if only.folder && only.name == CONTENTS[1..] => self.nothing_in_it().await?,
            _ => found.is_empty(),
        };
        Ok(Error::NoVault { empty })
    }

    /// Whether only empty folders are left of an attempt to create a vault.
    async fn nothing_in_it(&self) -> Result<bool> {
        for entry in self.inner.list(CONTENTS).await? {
            if !entry.folder || !self.inner.list(&format!("{CONTENTS}/{}", entry.name)).await?.is_empty() {
                return Ok(false);
            }
        }
        Ok(true)
    }

    async fn create_vault(&self) -> Result<()> {
        if self.password.chars().count() < SHORTEST_PASSWORD {
            return Err(Error::Vault(format!("its password needs at least {SHORTEST_PASSWORD} characters")));
        }
        let mut opened = self.opened.lock().await;
        match self.unlock().await {
            Err(Error::NoVault { empty: true }) => {}
            Err(error) => return Err(error),
            Ok(_) => return Err(Error::Exists),
        }
        let key = Key::random()?;
        let (names, token) = (Names::new(&key), key.token(&new_id()?)?);
        let password = self.password.clone();
        let (key, locked) = apart(move || key.lock(&password).map(|locked| (key, locked))).await?;
        let config = key.config(token.as_bytes())?;
        let open = Open { key, names, config };
        if self.inner.look("/", true).await == Err(Error::Absent) {
            self.inner.create_folder("/").await?;
        }
        let place = open.place("");
        let mut locks = false;
        let steps = async {
            // Not every server creates two folders at once.
            self.inner.create_folder(CONTENTS).await?;
            self.add_place(&open, "").await?;
            self.put(LOCKED, locked).await?;
            locks = true;
            // Without this one it is no vault. So nobody ever sees half of one.
            self.put(CONFIG, token).await
        };
        if let Err(error) = steps.await {
            // After a lost answer the vault may be complete. Then nothing of it may go away.
            if matches!(self.inner.look(CONFIG, false).await, Err(Error::Absent)) {
                let _ = self.inner.delete_folder(&place).await;
                if locks {
                    let _ = self.inner.delete_file(LOCKED, None).await;
                }
            }
            return Err(error);
        }
        // Read back from the server, with the password.
        *opened = Opened::Yes(Arc::new(self.unlock().await?));
        Ok(())
    }

    /// A small new file that is stored as it is.
    async fn put(&self, file: &str, content: impl Into<Bytes>) -> Result<()> {
        let source = Source::bytes(content);
        self.inner.replace(file, &Expect::Absent, &source, &Progress::default()).await.map(drop)
    }

    /// The place for the content of a new folder.
    async fn add_place(&self, open: &Open, id: &str) -> Result<()> {
        let place = open.place(id);
        if let Some((around, _)) = split(&place) {
            self.inner.create_folder(around).await?;
        }
        self.inner.create_folder(&place).await?;
        let mut copy = Vec::new();
        content::seal_all(&open.key, open.config.combo, id.as_bytes(), |part| {
            copy.extend_from_slice(part);
            Ok(())
        })?;
        self.put(&format!("{place}/{COPY}"), copy).await
    }
}

/// Finding the way.
impl Vault {
    /// The id of a folder. What was seen longer ago than `own` is asked for again, and the folders around it if that
    /// was longer ago than `above`. All of them are asked at the same time.
    async fn id(&self, open: &Open, path: &str, own: Duration, above: Duration) -> Result<String> {
        let path = path.trim_end_matches('/');
        let levels: Vec<&str> = path
            .match_indices('/')
            .skip(1)
            .map(|(at, _)| &path[..at])
            .chain([path])
            .filter(|l| !l.is_empty())
            .collect();
        let known: Vec<Option<Known>> = {
            let folders = lock(&self.folders);
            levels.iter().map(|level| folders.get(*level).cloned()).collect()
        };
        let asks = levels.iter().enumerate().map(|(at, level)| {
            let around =
                if at == 0 { Some(String::new()) } else { known[at - 1].as_ref().map(|known| known.id.clone()) };
            let limit = if at + 1 == levels.len() { own } else { above };
            let fresh = known[at].clone().filter(|known| known.seen.elapsed() < limit);
            async move {
                let around = around?;
                match fresh.filter(|known| known.above == around) {
                    Some(known) => Some((around, false, Ok(known.id))),
                    None => Some((around.clone(), true, self.ask(open, &around, level).await)),
                }
            }
        });
        let answers: Vec<_> = stream::iter(asks.collect::<Vec<_>>()).buffered(MANY).collect().await;
        let mut id = String::new();
        for (level, answer) in levels.into_iter().zip(answers) {
            let (asked, found) = match answer {
                Some((around, asked, found)) if around == id => (asked, found),
                _ => (true, self.ask(open, &id, level).await),
            };
            match found {
                Ok(found) => {
                    if asked {
                        self.learn(level, &id, &found);
                    }
                    id = found;
                }
                Err(error) => {
                    if error == Error::Absent {
                        self.forget(level);
                    }
                    return Err(error);
                }
            }
        }
        Ok(id)
    }

    /// The id of this folder, from the server.
    async fn ask(&self, open: &Open, around: &str, path: &str) -> Result<String> {
        let name = split(path).map_or("", |(_, name)| name);
        self.ask_at(&self.spot(open, around, name, false).await?).await
    }

    async fn ask_at(&self, spot: &Spot) -> Result<String> {
        let id = self.inner.small(&spot.id(), LONGEST_ID).await?;
        // An empty id would be the top folder.
        String::from_utf8(id.to_vec()).ok().filter(|id| !id.is_empty()).ok_or(Error::Damaged)
    }

    fn learn(&self, path: &str, above: &str, id: &str) {
        let known = Known { id: id.to_owned(), above: above.to_owned(), seen: Instant::now() };
        lock(&self.folders).insert(path.to_owned(), known);
    }

    fn forget(&self, path: &str) {
        let inside = format!("{path}/");
        lock(&self.folders).retain(|known, _| known != path && !known.starts_with(&inside));
    }

    /// What was in this folder does not count any more, because something was changed from here.
    fn unsee(&self, id: &str) {
        lock(&self.looked).remove(id);
    }

    fn forget_key(&self, file: &str) {
        lock(&self.keys).retain(|(known, _, _)| known != file);
    }

    /// Asks something about the folder that is known here, and at the same time whether it is still that one.
    async fn inside<T, F: Future<Output = Result<T>>>(
        &self,
        open: &Open,
        folder: &str,
        ask: impl Fn(String) -> F,
    ) -> Result<(String, Result<T>)> {
        let folder = folder.trim_end_matches('/');
        let known = if folder.is_empty() {
            Some(String::new())
        } else {
            lock(&self.folders).get(folder).map(|known| known.id.clone())
        };
        let Some(known) = known else {
            let id = self.id(open, folder, Duration::ZERO, TRUST).await?;
            let answer = ask(id.clone()).await;
            return Ok((id, answer));
        };
        let (id, answer) = join!(self.id(open, folder, Duration::ZERO, TRUST), ask(known.clone()));
        let id = id?;
        if id == known {
            return Ok((id, answer));
        }
        let answer = ask(id.clone()).await;
        Ok((id, answer))
    }

    /// Where this name is. Accents can be written in two ways, and Cryptomator always takes the short one. Something
    /// else may have been written by another program. For something new, that must not be a guess.
    async fn spot(&self, open: &Open, folder: &str, name: &str, new: bool) -> Result<Spot> {
        let spot = open.spot(folder, name);
        if is_nfc(name) {
            return Ok(spot);
        }
        let known = lock(&self.odd).get(&spot.entry).copied().filter(|_| !new);
        let odd = match known {
            Some(odd) => odd,
            None => {
                let odd = self.kind(&spot).await? != Kind::Nothing;
                lock(&self.odd).insert(spot.entry.clone(), odd);
                odd
            }
        };
        Ok(if odd { spot } else { open.spot(folder, &name.nfc().collect::<String>()) })
    }

    async fn kind(&self, spot: &Spot) -> Result<Kind> {
        // A long name is never a file itself. Everything else is asked first whether it is one, because some servers
        // call it a mistake to look into a file.
        if spot.long.is_none() && self.is_file(spot).await? {
            return Ok(Kind::File);
        }
        let kind = match self.inner.list(&spot.entry).await {
            Ok(inside) => kind_of(&inside),
            Err(Error::Absent) => Kind::Nothing,
            Err(error) => return Err(error),
        };
        // And others say that it is an empty folder, if somebody has put it there since then.
        if kind == Kind::Shell && spot.long.is_none() && self.is_file(spot).await? {
            return Ok(Kind::File);
        }
        Ok(kind)
    }

    async fn is_file(&self, spot: &Spot) -> Result<bool> {
        match self.inner.look(&spot.entry, false).await {
            Ok(_) => Ok(true),
            Err(Error::Absent) => Ok(false),
            Err(error) => Err(error),
        }
    }

    /// Makes sure that nothing has this name.
    async fn free(&self, spot: &Spot) -> Result<()> {
        match self.kind(spot).await? {
            Kind::Nothing => Ok(()),
            Kind::File | Kind::Folder => Err(Error::Exists),
            Kind::Strange => Err(strange()),
            // It would be in the way of a file.
            Kind::Shell if spot.long.is_none() => self.clear(spot).await,
            Kind::Shell => Ok(()),
        }
    }

    /// Removes what was left behind when somebody stopped in the middle. Somebody else may be putting something there
    /// right now. So it leaves its place first, and comes back if there is more to it.
    async fn clear(&self, spot: &Spot) -> Result<()> {
        if !self.inner.moves_folders() {
            // Without real folders, this is in nobody's way.
            return Ok(());
        }
        let place = spot.entry.rsplit_once('/').map_or("", |(place, _)| place);
        let rest = Spot { name: String::new(), entry: format!("{place}/{}", away()), long: None };
        let kind = match self.inner.rename(&spot.entry, &rest.entry, true).await {
            Ok(()) => self.kind(&rest).await,
            Err(Error::Absent) => return Ok(()),
            Err(error) => Err(error),
        };
        if kind == Ok(Kind::Shell) {
            return self.inner.delete_folder(&rest.entry).await;
        }
        let back = self.inner.rename(&rest.entry, &spot.entry, true).await;
        kind?;
        back.and(Err(Error::Exists))
    }

    /// The folder on the server that stands for a long name or for a folder.
    async fn shell(&self, spot: &Spot) -> Result<()> {
        self.inner.create_folder(&spot.entry).await?;
        let Some(long) = &spot.long else { return Ok(()) };
        match self.put(&format!("{}/{NAME}", spot.entry), long.clone()).await {
            Ok(()) | Err(Error::Exists) => Ok(()),
            Err(error) => Err(error),
        }
    }

    /// Removes what is left of an entry whose heart is gone. If that fails, nobody sees it anyway.
    async fn strip(&self, spot: &Spot) {
        if self.kind(spot).await == Ok(Kind::Shell) {
            let _ = if self.inner.moves_folders() {
                self.clear(spot).await
            } else {
                self.inner.delete_folder(&spot.entry).await
            };
        }
    }

    /// Whether this folder is still the one with this id. If not, whatever was just written is where nobody sees it,
    /// and has to be written again.
    async fn still(&self, open: &Open, folder: &str, id: &str) -> Result<()> {
        match self.id(open, folder, Duration::ZERO, Duration::ZERO).await {
            Ok(now) if now == id => Ok(()),
            Ok(_) => Err(Error::Absent),
            Err(error) => Err(error),
        }
    }
}

/// What an entry is that is a folder on the server.
fn kind_of(inside: &[Entry]) -> Kind {
    let has = |name| inside.iter().any(|entry| entry.name == name);
    if has(ID) {
        Kind::Folder
    } else if has(CONTENT) {
        Kind::File
    } else if inside.iter().all(|entry| entry.name == NAME || entry.name.starts_with('.')) {
        // Some systems put hidden files of their own everywhere.
        Kind::Shell
    } else {
        Kind::Strange
    }
}

/// This place, and after that the ones with the same name and a number.
fn others<'a>(open: &'a Open, spot: &'a Spot, above: &'a str, folder: bool) -> impl Iterator<Item = Spot> + Send + 'a {
    let (stem, end) = spot.name.rsplit_once('.').filter(|(stem, _)| !folder && !stem.is_empty()).unzip();
    let other = move |number: u32| match (stem, end) {
        (Some(stem), Some(end)) => format!("{stem} {number}.{end}"),
        _ => format!("{} {number}", spot.name),
    };
    std::iter::once(spot.clone()).chain((2..10).map(move |number| open.spot(above, &other(number))))
}

fn strange() -> Error {
    Error::Refused("something that Mountli cannot show has this name".to_owned())
}

/// Looking and reading.
impl Vault {
    async fn list_folder(&self, folder: &str) -> Result<Vec<Entry>> {
        let open = self.opened().await?;
        let folder = folder.trim_end_matches('/');
        let open = &*open;
        let list = |id: String| async move { self.inner.list(&open.place(&id)).await };
        let listed = self.inside(open, folder, list).await?;
        let (id, entries) = match listed {
            (id, Ok(entries)) => (id, entries),
            // The folder is there and its content is not. That must not look like an empty folder.
            (_, Err(Error::Absent)) => return Err(self.without_content(folder).await),
            (_, Err(error)) => return Err(error),
        };
        let found = entries.into_iter().map(|entry| self.show(open, &id, folder, entry));
        let found: Vec<Found> = stream::iter(found.collect::<Vec<_>>()).buffered(MANY).try_collect().await?;
        let mut shown = Vec::with_capacity(found.len());
        let mut hidden = 0;
        for found in found {
            match found {
                Found::Entry(entry) => shown.push(entry),
                Found::Hidden => hidden += 1,
                Found::Nothing => {}
            }
        }
        if hidden > 0 {
            tracing::debug!("{hidden} entries of an encrypted folder cannot be shown");
        }
        lock(&self.looked).insert(id, versions(&shown));
        Ok(shown)
    }

    async fn without_content(&self, folder: &str) -> Error {
        if folder.is_empty() {
            // Perhaps this is another vault by now, or the disk of the server is missing.
            *self.opened.lock().await = Opened::Not;
        }
        Error::Damaged
    }

    /// What a person sees of something on the server.
    async fn show(&self, open: &Open, folder: &str, path: &str, entry: Entry) -> Result<Found> {
        let sealed = format!("{}/{}", open.place(folder), entry.name);
        if entry.name.ends_with(NORMAL) && entry.name != COPY {
            let Some(name) = open.names.open(folder, &entry.name) else { return Ok(Found::Hidden) };
            if !self.valid(open, folder, &name, &sealed) {
                return Ok(Found::Hidden);
            }
            if !entry.folder {
                return Ok(Found::Entry(open.file(&name, entry)));
            }
            let path = format!("{path}/{name}");
            if lock(&self.folders).get(&path).is_some_and(|known| known.above == folder) {
                return Ok(Found::Entry(Entry { name, ..entry }));
            }
            let spot = open.spot(folder, &name);
            return match self.ask_at(&spot).await {
                Ok(id) => {
                    self.learn(&path, folder, &id);
                    Ok(Found::Entry(Entry { name, ..entry }))
                }
                // It is a folder. Whoever opens it learns that something is wrong with it.
                Err(Error::Damaged) => Ok(Found::Entry(Entry { name, ..entry })),
                Err(Error::Absent) => match self.kind(&spot).await? {
                    Kind::Strange => Ok(Found::Hidden),
                    _ => Ok(Found::Nothing),
                },
                Err(error) => Err(error),
            };
        }
        if !entry.folder || !entry.name.ends_with(SHORT) {
            return Ok(Found::Nothing);
        }
        let inside = match self.inner.list(&sealed).await {
            Err(Error::Absent) => return Ok(Found::Nothing),
            inside => inside?,
        };
        let kind = kind_of(&inside);
        if kind == Kind::Shell {
            return Ok(Found::Nothing);
        }
        let Some(name) = self.long_name(open, folder, &sealed, &entry.name).await? else { return Ok(Found::Hidden) };
        Ok(match kind {
            Kind::Folder => Found::Entry(Entry { name, ..entry }),
            Kind::File => match inside.into_iter().find(|inside| inside.name == CONTENT) {
                Some(content) => Found::Entry(open.file(&name, content)),
                None => Found::Nothing,
            },
            _ => Found::Hidden,
        })
    }

    async fn long_name(&self, open: &Open, folder: &str, entry: &str, short: &str) -> Result<Option<String>> {
        let known = lock(&self.names).get(short).cloned();
        let long = match known {
            Some(long) => long,
            None => {
                let long = match self.inner.small(&format!("{entry}/{NAME}"), LONGEST_NAME).await {
                    Err(Error::Absent | Error::Damaged) => return Ok(None),
                    long => long?,
                };
                let Ok(long) = String::from_utf8(long.to_vec()) else { return Ok(None) };
                if names::shorten(&long) != short {
                    return Ok(None);
                }
                lock(&self.names).insert(short.to_owned(), long.clone());
                long
            }
        };
        Ok(open.names.open(folder, &long).filter(|name| self.valid(open, folder, name, entry)))
    }

    /// Whether somebody who asks for this name gets to this entry, and not to another one or to none.
    fn valid(&self, open: &Open, folder: &str, name: &str, entry: &str) -> bool {
        let valid = !name.is_empty() && !name.contains(['/', '\0']) && open.spot(folder, name).entry == entry;
        if valid && !is_nfc(name) {
            lock(&self.odd).insert(entry.to_owned(), true);
        }
        valid
    }

    async fn look_at(&self, path: &str, folder: bool) -> Result<Entry> {
        let open = self.opened().await?;
        let Some((around, name)) = split(path) else {
            if !folder {
                return Err(Error::Absent);
            }
            return match self.inner.look(&open.place(""), true).await {
                Ok(about) => Ok(Entry { name: String::new(), ..about }),
                Err(Error::Absent) => Err(self.without_content("").await),
                Err(error) => Err(error),
            };
        };
        if folder {
            self.id(&open, path, Duration::ZERO, TRUST).await?;
            return Ok(Entry { name: name.to_owned(), folder, size: 0, modified: None, mark: None });
        }
        let open = &open;
        let look = |id: String| async move {
            let spot = self.spot(open, &id, name, false).await?;
            Ok(open.file(&spot.name, self.inner.look(&spot.file(), false).await?))
        };
        self.inside(open, around, look).await?.1
    }

    async fn read(&self, file: &str, range: Range<u64>, mark: Option<&Mark>, size: Option<u64>) -> Result<Pieces> {
        let open = self.opened().await?;
        let (around, name) = split(file).ok_or(Error::Absent)?;
        let trust = if mark.is_some() { ALWAYS } else { TRUST };
        let id = self.id(&open, around, trust, trust).await?;
        let spot = self.spot(&open, &id, name, false).await?;
        match self.read_at(&open, spot.file(), range.clone(), mark, size).await {
            Err(Error::Absent) if mark.is_some() => {
                // Perhaps its folder is another one by now.
                let now = self.id(&open, around, Duration::ZERO, Duration::ZERO).await?;
                if now == id {
                    return Err(Error::Absent);
                }
                let spot = self.spot(&open, &now, name, false).await?;
                self.read_at(&open, spot.file(), range, mark, size).await
            }
            answer => answer,
        }
    }

    async fn read_at(
        &self,
        open: &Open,
        file: String,
        mut range: Range<u64>,
        mark: Option<&Mark>,
        size: Option<u64>,
    ) -> Result<Pieces> {
        let combo = open.config.combo;
        let (mut mark, mut size) = (mark.cloned(), size);
        // Both the end of the last piece and the version for more than one question have to be known.
        if (size.is_none() && !range.end.is_multiple_of(PIECE)) || (mark.is_none() && range.start >= PIECE) {
            let about = self.inner.look(&file, false).await?;
            size = Some(combo.plain(about.size).ok_or(Error::Damaged)?);
            mark = mark.or(about.mark);
        }
        range.end = range.end.min(size.unwrap_or(range.end));
        if range.is_empty() {
            return Ok(stream::empty().boxed());
        }
        let expected = size.map(|size| combo.sealed(size));
        let flow = match self.start(open, &file, range, mark.as_ref(), size).await {
            Ok(flow) => flow,
            Err(error) => return Err(why(&self.inner, &file, mark.as_ref(), expected, error).await),
        };
        let inner = self.inner.clone();
        // If a piece is not valid, a look tells whether the file is damaged or only another one.
        let plain = stream::try_unfold((flow, inner, file, mark), move |(mut flow, inner, file, mark)| async move {
            match flow.next().await {
                Ok(Some(piece)) => Ok(Some((piece, (flow, inner, file, mark)))),
                Ok(None) => Ok(None),
                Err(error) => {
                    drop(flow);
                    Err(why(&inner, &file, mark.as_ref(), expected, error).await)
                }
            }
        });
        Ok(plain.boxed())
    }

    async fn start(
        &self,
        open: &Open,
        file: &str,
        range: Range<u64>,
        mark: Option<&Mark>,
        size: Option<u64>,
    ) -> Result<Flow> {
        let combo = open.config.combo;
        let pieces = range.start / PIECE..range.end.div_ceil(PIECE);
        let mut sealed = combo.range(pieces.clone(), size.unwrap_or(range.end));
        let mut key = mark.and_then(|mark| {
            let keys = lock(&self.keys);
            keys.iter().find(|(known, version, _)| *known == file && version == mark).map(|(_, _, key)| key.clone())
        });
        if key.is_none() && pieces.start == 0 {
            sealed.start = 0;
        } else if key.is_none() {
            let mut header = BytesMut::new();
            let mut pieces = self.inner.stream(file, 0..combo.header(), mark).await?;
            while let Some(piece) = pieces.next().await {
                header.extend_from_slice(&piece?);
            }
            key = Some(self.keep(open, file, mark, &header)?);
        }
        let mut flow = Flow {
            pieces: Some(self.inner.stream(file, sealed.clone(), mark).await?),
            missing: sealed.end - sealed.start,
            waiting: BytesMut::new(),
            number: pieces.start,
            skip: (range.start % PIECE) as usize,
            count: range.end - range.start,
            whole: combo.piece(),
            key,
        };
        if flow.key.is_none() {
            let header = flow.take(combo.header()).await?;
            flow.key = Some(self.keep(open, file, mark, &header)?);
        }
        Ok(flow)
    }

    async fn place_of(&self, open: &Open, file: &str) -> Result<String> {
        let (around, name) = split(file).ok_or(Error::Absent)?;
        let id = self.id(open, around, TRUST, TRUST).await?;
        Ok(self.spot(open, &id, name, false).await?.file())
    }

    async fn find_versions(&self, file: &str) -> Result<Vec<Version>> {
        let open = self.opened().await?;
        let found = self.inner.versions(&self.place_of(&open, file).await?).await?;
        // No encrypted file has just any size. Something else was there once.
        let plain = |version: Version| Some(Version { size: open.config.combo.plain(version.size)?, ..version });
        Ok(found.into_iter().filter_map(plain).collect())
    }

    async fn read_version(&self, file: &str, version: &Version) -> Result<Pieces> {
        let open = self.opened().await?;
        let combo = open.config.combo;
        let sealed = Version { size: combo.sealed(version.size), ..version.clone() };
        let pieces = self.inner.version(&self.place_of(&open, file).await?, &sealed).await?;
        let mut flow = Flow {
            pieces: Some(pieces),
            missing: sealed.size,
            waiting: BytesMut::new(),
            key: None,
            number: 0,
            whole: combo.piece(),
            skip: 0,
            count: version.size,
        };
        // Every version has a key of its own.
        let header = flow.take(combo.header()).await?;
        flow.key = Some(Arc::new(FileKey::open(&open.key, combo, &header)?));
        let next = |mut flow: Flow| async move { Ok(flow.next().await?.map(|piece| (piece, flow))) };
        Ok(stream::try_unfold(flow, next).boxed())
    }

    fn keep(&self, open: &Open, file: &str, mark: Option<&Mark>, header: &[u8]) -> Result<Arc<FileKey>> {
        let key = Arc::new(FileKey::open(&open.key, open.config.combo, header)?);
        if let Some(mark) = mark {
            let mut keys = lock(&self.keys);
            keys.truncate(KEYS - 1);
            keys.push_front((file.to_owned(), mark.clone(), key.clone()));
        }
        Ok(key)
    }
}

/// Something is not as expected: the file is damaged, or only another one than a moment ago. Runs when nothing else of
/// this file is on its way, because that may use the only connection.
async fn why(inner: &Storage, file: &str, mark: Option<&Mark>, size: Option<u64>, error: Error) -> Error {
    if !matches!(error, Error::Damaged | Error::Changed) {
        return error;
    }
    match inner.look(file, false).await {
        Ok(about) if mark.is_some_and(|mark| !about.mark.as_ref().is_some_and(|now| now.same(mark))) => Error::Changed,
        Ok(about) if size.is_some_and(|size| size != about.size) => Error::Damaged,
        Ok(_) => error,
        Err(error) => error,
    }
}

/// A part of a file on its way from the server.
struct Flow {
    pieces: Option<Pieces>,
    /// How much is still to come from the server.
    missing: u64,
    waiting: BytesMut,
    key: Option<Arc<FileKey>>,
    number: u64,
    /// The size of a whole piece on the server.
    whole: u64,
    /// What nobody asked for at the start, and how much was asked for after that.
    skip: usize,
    count: u64,
}

impl Flow {
    async fn take(&mut self, count: u64) -> Result<BytesMut> {
        while (self.waiting.len() as u64) < count {
            // The file is shorter than it should be. A connection that breaks is another error.
            let piece = self.pieces.as_mut().ok_or(Error::Damaged)?.next().await.ok_or(Error::Damaged)??;
            self.missing = self.missing.saturating_sub(piece.len() as u64);
            self.waiting.extend_from_slice(&piece);
        }
        Ok(self.waiting.split_to(count as usize))
    }

    async fn next(&mut self) -> Result<Option<Bytes>> {
        while self.count > 0 {
            let size = self.whole.min(self.waiting.len() as u64 + self.missing);
            let piece = self.take(size).await?;
            let mut plain = self.key.as_ref().ok_or(Error::Damaged)?.read(self.number, piece)?;
            self.number += 1;
            let _ = plain.split_to(std::mem::take(&mut self.skip).min(plain.len()));
            plain.truncate(self.count.min(plain.len() as u64) as usize);
            self.count -= plain.len() as u64;
            if !plain.is_empty() {
                return Ok(Some(plain));
            }
            if self.missing == 0 && self.waiting.is_empty() {
                return Err(Error::Damaged);
            }
        }
        // The storage below may want to hear that this is the end.
        if let Some(mut pieces) = self.pieces.take() {
            let _ = pieces.next().await;
        }
        Ok(None)
    }
}

/// Changing something.
impl Vault {
    async fn write(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<Entry> {
        let open = self.opened().await?;
        let (around, name) = split(file).ok_or_else(|| Error::Refused("a file needs a name".to_owned()))?;
        let new = *expect == Expect::Absent;
        let id = self.id(&open, around, TRUST, TRUST).await?;
        let spot = self.spot(&open, &id, name, new).await?;
        if new {
            self.free(&spot).await?;
        }
        let sealed = {
            let (open, source) = (open.clone(), source.clone());
            let size = open.config.combo.sealed(source.size());
            apart(move || {
                source.rewritten(size, |plain, write| content::seal_all(&open.key, open.config.combo, plain, write))
            })
            .await?
        };
        if new && spot.long.is_some() {
            self.shell(&spot).await?;
        }
        let written = self.inner.replace(&spot.file(), expect, &sealed, progress).await;
        self.forget_key(&spot.file());
        self.unsee(&id);
        let written = written?;
        if spot.long.is_some() {
            // Somebody may have moved the old one away, and the new content is there without its name.
            self.shell(&spot).await?;
        }
        self.still(&open, around, &id).await?;
        Ok(Entry { name: spot.name, size: source.size(), ..written })
    }

    async fn shift(&self, from: &str, to: &str, folder: bool) -> Result<()> {
        let open = self.opened().await?;
        let (from, to) = (from.trim_end_matches('/'), to.trim_end_matches('/'));
        let top = || Error::Refused("the top folder cannot move".to_owned());
        let ((from_around, from_name), (around, name)) = (split(from).ok_or_else(top)?, split(to).ok_or_else(top)?);
        if to.starts_with(&format!("{from}/")) {
            return Err(Error::Refused("a folder cannot move into itself".to_owned()));
        }
        let now = Duration::ZERO;
        let (one, two) = join!(self.id(&open, from_around, now, now), self.id(&open, around, now, now));
        let (one, two) = (one?, two?);
        let source = self.spot(&open, &one, from_name, false).await?;
        let target = self.spot(&open, &two, name, true).await?;
        if source.entry == target.entry {
            return Ok(());
        }
        let id = if folder { Some(self.ask_at(&source).await?) } else { None };
        if id.is_none() {
            self.inner.look(&source.file(), false).await?;
        }
        match self.free(&target).await {
            // An earlier attempt got this far: both names stand for the same folder.
            Err(Error::Exists) if id.is_some() && self.ask_at(&target).await.ok() == id => {
                self.inner.delete_file(&source.id(), None).await?;
                self.strip(&source).await;
            }
            Err(error) => return Err(error),
            Ok(()) => self.carry(&source, &target, folder).await?,
        }
        self.forget(from);
        self.forget(to);
        self.forget_key(&source.file());
        self.forget_key(&target.file());
        self.unsee(&one);
        self.unsee(&two);
        let moved = Stray { from: source, above: one, to: target, folder, around: around.to_owned(), id: two };
        let answer = self.settle(&open, &moved).await;
        if !matches!(answer, Ok(()) | Err(Error::Absent)) {
            lock(&self.strays).push(moved);
        }
        answer
    }

    /// Moves something back if the folder that it went to is gone, because nobody would ever find it there.
    async fn settle(&self, open: &Open, moved: &Stray) -> Result<()> {
        match self.still(open, &moved.around, &moved.id).await {
            Err(Error::Absent) => {
                self.carry_back(open, &moved.to, &moved.from, &moved.above, moved.folder).await?;
                Err(Error::Absent)
            }
            answer => answer,
        }
    }

    /// Gives an entry another place. The content of a folder stays where it is.
    async fn carry(&self, source: &Spot, target: &Spot, folder: bool) -> Result<()> {
        if source.long.is_none() && target.long.is_none() && (!folder || self.inner.moves_folders()) {
            return self.inner.rename(&source.entry, &target.entry, folder).await;
        }
        if folder || target.long.is_some() {
            self.shell(target).await?;
        }
        self.inner.rename(&source.heart(folder), &target.heart(folder), false).await?;
        if folder || source.long.is_some() {
            self.strip(source).await;
        }
        Ok(())
    }

    async fn remove_file(&self, file: &str, mark: Option<&Mark>) -> Result<()> {
        let open = self.opened().await?;
        let (around, name) = split(file).ok_or(Error::Absent)?;
        let id = self.id(&open, around, Duration::ZERO, Duration::ZERO).await?;
        let spot = self.spot(&open, &id, name, false).await?;
        if mark.is_none() {
            // A folder by this name holds the only way to its content.
            self.inner.look(&spot.file(), false).await?;
        }
        self.inner.delete_file(&spot.file(), mark).await?;
        self.forget_key(&spot.file());
        self.unsee(&id);
        if spot.long.is_some() {
            self.strip(&spot).await;
        }
        Ok(())
    }

    /// Everything in this folder, if all of it can be shown.
    async fn content(&self, open: &Open, id: &str, path: &str) -> Result<Vec<Entry>> {
        let entries = match self.inner.list(&open.place(id)).await {
            Err(Error::Absent) => return Ok(Vec::new()),
            entries => entries?,
        };
        let found = entries.into_iter().map(|entry| self.show(open, id, path, entry));
        let found: Vec<Found> = stream::iter(found.collect::<Vec<_>>()).buffered(MANY).try_collect().await?;
        let mut shown = Vec::with_capacity(found.len());
        for found in found {
            match found {
                Found::Entry(entry) => shown.push(entry),
                Found::Nothing => {}
                Found::Hidden => {
                    tracing::warn!("an encrypted folder stays, because something in it cannot be shown");
                    return Err(Error::Changed);
                }
            }
        }
        Ok(shown)
    }

    /// Looks at a folder that should be deleted. Returns the folders in it.
    async fn below(&self, open: &Open, folder: &mut Leaving) -> Result<Vec<Leaving>> {
        let entries = self.content(open, &folder.id, &folder.path).await?;
        // Whoever wants to delete it has looked at it before. Nothing may have come since then.
        if lock(&self.looked).remove(&folder.id).is_some_and(|seen| seen != versions(&entries)) {
            return Err(Error::Changed);
        }
        let mut found = Vec::new();
        for entry in entries {
            if entry.folder {
                let spot = open.spot(&folder.id, &entry.name);
                let id = self.ask_at(&spot).await?;
                found.push(Leaving::new(format!("{}/{}", folder.path, entry.name), id, &folder.id, spot));
            } else {
                folder.known.insert(version(&entry));
            }
        }
        Ok(found)
    }

    async fn remove_folder(&self, folder: &str) -> Result<()> {
        self.finish().await;
        let open = self.opened().await?;
        let folder = folder.trim_end_matches('/');
        let top = || Error::Refused("the top folder cannot be deleted".to_owned());
        let (around, name) = split(folder).ok_or_else(top)?;
        let id = self.id(&open, folder, Duration::ZERO, Duration::ZERO).await?;
        let above = self.id(&open, around, ALWAYS, ALWAYS).await?;
        let spot = self.spot(&open, &above, name, false).await?;
        // Looks at everything before anything is deleted.
        let mut seen = HashSet::from([id.clone()]);
        let mut levels = vec![vec![Leaving::new(folder.to_owned(), id, &above, spot)]];
        while let Some(level) = levels.last_mut().filter(|level| !level.is_empty()) {
            let asks: Vec<_> = level.iter_mut().map(|folder| self.below(&open, folder)).collect();
            let next: Vec<_> = stream::iter(asks).buffered(MANY).try_collect().await?;
            let next: Vec<_> = next.into_iter().flatten().collect();
            if !next.iter().all(|folder| seen.insert(folder.id.clone())) {
                // Two names for one folder, or a folder in itself. Cryptomator can repair that.
                return Err(Error::Damaged);
            }
            levels.push(next);
        }
        let _busy = self.deleting.read().await;
        // The deepest first, so that whatever stops this, it can be repeated.
        for level in levels.into_iter().rev() {
            let work: Vec<_> = level.into_iter().map(|folder| self.remove_one(&open, folder)).collect();
            stream::iter(work).buffer_unordered(MANY).try_collect::<Vec<()>>().await?;
        }
        Ok(())
    }

    /// Deletes one folder, with the files in it. Its entry leaves first, because from then on nobody puts anything into
    /// it without noticing. What is left after an interruption is content that nobody sees, and not a folder that
    /// nobody can open.
    async fn remove_one(&self, open: &Open, mut folder: Leaving) -> Result<()> {
        match self.ask_at(&folder.spot).await {
            Ok(now) if now == folder.id => {}
            // Somebody has moved it out of here in the meantime, and still needs its content.
            Ok(_) | Err(Error::Absent) => return Err(Error::Changed),
            Err(error) => return Err(error),
        }
        // After an interrupted move, two names can stand for the same folder.
        let other = lock(&self.folders)
            .iter()
            .find(|(other, known)| **other != folder.path && known.id == folder.id)
            .map(|(other, _)| other.clone());
        if let Some(other) = other
            && self.still(open, &other, &folder.id).await.is_ok()
        {
            return self.inner.delete_folder(&folder.spot.entry).await;
        }
        if self.inner.moves_folders() {
            folder.away = Some(format!("{}/{}", open.place(&folder.above), away()));
        }
        // If an answer gets lost, this is looked at again later.
        lock(&self.leaving).push(folder.clone());
        let gone = match &folder.away {
            Some(away) => self.inner.rename(&folder.spot.entry, away, true).await,
            None => self.inner.delete_folder(&folder.spot.entry).await,
        };
        if gone == Err(Error::Absent) {
            self.left(&folder);
            return Err(Error::Changed);
        }
        gone?;
        folder.gone = true;
        self.left(&folder);
        lock(&self.leaving).push(folder.clone());
        self.forget(&folder.path);
        self.empty(open, &folder).await
    }

    /// Nothing more has to be done about this folder.
    fn left(&self, folder: &Leaving) {
        lock(&self.leaving).retain(|other| other.id != folder.id);
    }

    /// Deletes the content of a folder that has no entry any more. If something has come into it that nobody has
    /// decided about, the folder comes back.
    async fn empty(&self, open: &Open, folder: &Leaving) -> Result<()> {
        let new = match self.content(open, &folder.id, &folder.path).await {
            Ok(entries) => entries.iter().any(|entry| !folder.known.contains(&version(entry))),
            Err(Error::Changed) => true,
            Err(error) => return Err(error),
        };
        if new {
            self.bring_back(open, folder).await?;
            self.left(folder);
            return Err(Error::Changed);
        }
        match self.inner.delete_folder(&open.place(&folder.id)).await {
            Ok(()) | Err(Error::Absent) => {}
            Err(error) => return Err(error),
        }
        if let Some(away) = &folder.away {
            self.inner.delete_folder(away).await?;
        }
        self.left(folder);
        Ok(())
    }

    async fn bring_back(&self, open: &Open, folder: &Leaving) -> Result<()> {
        if let Some(away) = &folder.away {
            let source = Spot { name: String::new(), entry: away.clone(), long: None };
            match self.carry_back(open, &source, &folder.spot, &folder.above, true).await {
                Err(Error::Absent) => {}
                answer => return answer,
            }
        }
        for target in others(open, &folder.spot, &folder.above, true) {
            let entry = async {
                self.shell(&target).await?;
                self.put(&target.id(), folder.id.clone()).await
            };
            match entry.await {
                Err(Error::Exists) => {}
                answer => return answer,
            }
        }
        Err(Error::Exists)
    }

    /// Carries something to where it was. If somebody has taken the name in the meantime, it gets a similar one.
    async fn carry_back(&self, open: &Open, source: &Spot, target: &Spot, above: &str, folder: bool) -> Result<()> {
        for target in others(open, target, above, folder) {
            match self.carry(source, &target, folder).await {
                Err(Error::Exists) => {}
                answer => return answer,
            }
        }
        Err(Error::Exists)
    }

    /// Goes on with everything that an error has stopped.
    async fn finish(&self) {
        let Ok(_alone) = self.deleting.try_write() else { return };
        let (leaving, strays) = (lock(&self.leaving).clone(), std::mem::take(&mut *lock(&self.strays)));
        if leaving.is_empty() && strays.is_empty() {
            return;
        }
        let Ok(open) = self.opened().await else {
            lock(&self.strays).extend(strays);
            return;
        };
        for folder in leaving {
            let gone = match &folder.away {
                _ if folder.gone => true,
                Some(away) => match self.inner.look(&format!("{away}/{ID}"), false).await {
                    Ok(_) => true,
                    Err(Error::Absent) => false,
                    Err(_) => break,
                },
                None => false,
            };
            if gone {
                let _ = self.empty(&open, &folder).await;
            } else {
                // It never left, as far as anybody knows.
                self.left(&folder);
            }
        }
        for moved in strays {
            if !matches!(self.settle(&open, &moved).await, Ok(()) | Err(Error::Absent)) {
                lock(&self.strays).push(moved);
            }
        }
    }

    async fn add_folder(&self, folder: &str) -> Result<()> {
        let open = self.opened().await?;
        // The top folder is always there.
        let Some((around, name)) = split(folder) else { return Ok(()) };
        let above = self.id(&open, around, TRUST, TRUST).await?;
        let spot = self.spot(&open, &above, name, true).await?;
        match self.kind(&spot).await? {
            // The rest of an earlier attempt is as good as a new one.
            Kind::Nothing | Kind::Shell => {}
            Kind::Folder => return self.ask_at(&spot).await.map(drop),
            Kind::File => return Err(Error::Exists),
            Kind::Strange => return Err(strange()),
        }
        let id = new_id()?;
        // The content comes first. So whoever sees the folder can also open it.
        self.add_place(&open, &id).await?;
        let entry = async {
            self.shell(&spot).await?;
            self.put(&spot.id(), id.clone()).await
        };
        let created = entry.await;
        self.unsee(&above);
        match created {
            Ok(()) => {}
            Err(error) => {
                // After a lost answer the folder may be there.
                if !matches!(error, Error::Unreachable(_)) {
                    let _ = self.inner.delete_folder(&open.place(&id)).await;
                }
                // Somebody else has created the same one at the same time.
                return if error == Error::Exists { Ok(()) } else { Err(error) };
            }
        }
        self.id(&open, folder, Duration::ZERO, Duration::ZERO).await.map(drop)
    }
}
