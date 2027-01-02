//! Talks to every kind of storage in the same way: list a folder, read any part of a file, and replace a file so that
//! the server always has either the complete old one or the complete new one.
//!
//! It never holds a whole file in memory, because on an iPhone there are about 20 MB for everything.

#[cfg(target_os = "android")]
mod certificates;
mod cloud;
mod crypt;
mod dal;
mod documents;
mod drive;
mod dropbox;
mod error;
mod ftp;
mod google;
mod http;
mod items;
mod local;
mod locks;
mod mark;
pub mod nextcloud;
pub mod oauth;
mod onedrive;
mod properties;
mod reader;
mod sealed;
mod sftp;
mod sharepoint;
mod smb;
mod speed;
mod target;
mod trash;
mod upload;
mod vault;
mod versions;
mod watch;

use std::{
    collections::HashMap,
    ops::Range,
    pin::Pin,
    sync::{
        Arc, Mutex, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use bytes::{Bytes, BytesMut};
use futures_util::{Stream, StreamExt};
use serde::{Deserialize, Serialize};

pub use error::{Error, Result};
pub use locks::LASTS as LOCK_LASTS;
pub use mark::Mark;
pub use oauth::Access;
pub use reader::Reader;
pub use speed::Speed;
pub use target::{Provider, Secrets, Target};
pub use trash::{Trash, Trashed};
pub use upload::{Progress, Source};
pub use versions::Version;
pub use watch::{Heard, Watch};

/// No answer for this long means that the server is gone. A program that waits for a file gets its error after twice
/// this time at the latest, because everything is tried once more.
const PATIENCE: Duration = Duration::from_secs(15);
/// After that, everything else fails at once for this long. Systems ask again right after an error, and without this
/// each of those questions would wait for a server that is known to be gone.
const REST: Duration = Duration::from_secs(3);
/// The start of every name that Mountli uses for a file that is not complete yet.
const UNFINISHED: &str = ".mountli-";
/// Nobody works on an unfinished file for longer than this.
const ABANDONED: Duration = Duration::from_secs(2 * 24 * 60 * 60);
/// The start of a name for something that left its place for a moment, for example while two files swap their names.
/// Unlike an unfinished file, it is the only copy, so nobody ever cleans it up.
pub const AWAY: &str = ".mountli-away-";
/// Most servers take names of up to 255 bytes, and a Nextcloud adds the time of the deletion.
const LONG: usize = 240;
/// Whoever moved it away does not come back. After this time everybody sees it again.
const LOST: Duration = Duration::from_secs(60 * 60);
/// A broken server can say anything. No real file is larger than 140 TB, and numbers above would stop more than this file.
const LARGEST: u64 = 1 << 47;
/// So many files in one folder are possible. Without an end, a broken server would fill the memory.
const MOST: usize = 1_000_000;
/// Long enough for a million files, and not for a server that always has one more.
const LISTING: Duration = Duration::from_secs(15 * 60);

/// The secret with the password of an encrypted folder, and the option that says that it is one, with its format.
pub const VAULT: &str = "vault";
/// The two formats.
pub const CRYPTOMATOR: &str = "cryptomator";
pub const RCLONE: &str = "rclone";
/// The secret with the second password of rclone, which not every folder has.
pub const VAULT_SALT: &str = "vaultSalt";
/// The secret with the finished key, in place of the passwords. To get it from a password takes 32 MB of memory, and on an
/// iPhone, the program for the files has less than that.
pub const VAULT_KEY: &str = "vaultKey";
/// The settings of rclone. They are not in the folder itself.
pub const VAULT_OPTIONS: [&str; 4] = ["vaultNames", "vaultFolders", "vaultSuffix", "vaultEncoding"];

/// A file on its way from the server.
pub type Pieces = Pin<Box<dyn Stream<Item = Result<Bytes>> + Send>>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// Which version this is. Folders have none.
    pub mark: Option<Mark>,
}

/// What must be on the server for a change to happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Expect {
    /// Nothing with this name.
    Absent,
    /// Still this version.
    Same(Mark),
}

impl Expect {
    fn check(&self, found: Result<Entry>) -> Result<()> {
        match (self, found) {
            (Self::Absent, Err(Error::Absent)) => Ok(()),
            (Self::Absent, Ok(_)) => Err(Error::Exists),
            (Self::Same(mark), Ok(entry)) if entry.mark.as_ref().is_some_and(|found| found.same(mark)) => Ok(()),
            (Self::Same(_), Ok(_)) => Err(Error::Changed),
            (_, Err(error)) => Err(error),
        }
    }

    /// Servers refuse both with the same words: a file that changed, and one that should not be there.
    fn meant(&self, error: impl Into<Error>) -> Error {
        match (self, error.into()) {
            (Self::Absent, Error::Changed) => Error::Exists,
            (_, error) => error,
        }
    }
}

/// What keeps Mountli from replacing a newer file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Guard {
    /// The server refuses it.
    Server,
    /// A look right before. A tiny gap remains.
    Look,
}

/// Room on the server, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub free: u64,
    pub total: u64,
}

#[derive(Debug)]
enum Service {
    Dal(Box<dal::Dal>),
    Sftp(Box<sftp::Sftp>),
    Ftp(Box<ftp::Ftp>),
    Smb(Box<smb::Smb>),
    Local(local::Local),
    /// On top of one of the others.
    Vault(Box<vault::Vault>),
    Crypt(Box<crypt::Crypt>),
}

/// Calls the same function of whatever service it is.
macro_rules! service {
    ($storage:expr, $name:ident($($argument:expr),*)) => {
        match $storage.service.as_ref() {
            Service::Dal(service) => service.$name($($argument),*).await,
            Service::Sftp(service) => service.$name($($argument),*).await,
            Service::Ftp(service) => service.$name($($argument),*).await,
            Service::Smb(service) => service.$name($($argument),*).await,
            Service::Local(service) => service.$name($($argument),*).await,
            Service::Vault(service) => service.$name($($argument),*).await,
            Service::Crypt(service) => service.$name($($argument),*).await,
        }
    };
}

/// One place with files. Cheap to clone.
///
/// Paths start with `/` and are written as people read them, without any encoding.
#[derive(Clone, Debug)]
pub struct Storage {
    service: Arc<Service>,
    /// When the server last gave no answer.
    gone: Arc<Mutex<Option<Instant>>>,
    /// Unfinished files that somebody left behind.
    abandoned: Arc<Mutex<Vec<String>>>,
    speed: Speed,
}

impl Storage {
    /// Prepares everything. Nothing is sent before the first question.
    pub fn new(target: &Target, secrets: &Secrets) -> Result<Self> {
        Self::with(target, secrets, &Access::default())
    }

    /// The same for somebody who can store a login that changes while it is used.
    pub fn with(target: &Target, secrets: &Secrets, access: &Access) -> Result<Self> {
        let service = match target.provider {
            Provider::Sftp => Service::Sftp(Box::new(sftp::Sftp::new(target, secrets)?)),
            Provider::Ftp => Service::Ftp(Box::new(ftp::Ftp::new(target, secrets)?)),
            Provider::Smb => Service::Smb(Box::new(smb::Smb::new(target, secrets)?)),
            Provider::Local => Service::Local(local::Local::new(target)?),
            _ => Service::Dal(Box::new(dal::Dal::new(target, secrets, access)?)),
        };
        let storage = Self::on(service, access.speed.clone());
        // The option stays when the password gets lost. Without it, the encrypted names would suddenly look like the
        // files of this person.
        if secrets.get(VAULT).is_empty() && secrets.get(VAULT_KEY).is_empty() && target.get(VAULT).is_empty() {
            return Ok(storage);
        }
        let service = match target.get(VAULT) {
            "" | CRYPTOMATOR => Service::Vault(Box::new(vault::Vault::new(storage, secrets))),
            RCLONE => Service::Crypt(Box::new(crypt::Crypt::new(storage, target, secrets)?)),
            _ => return Err(Error::Vault("this version of Mountli does not know its format".to_owned())),
        };
        // The storage below keeps to the limit, with what really goes to the server. Twice would be half as fast.
        Ok(Self::on(service, Speed::default()))
    }

    fn on(service: Service, speed: Speed) -> Self {
        Self { service: Arc::new(service), gone: Arc::default(), abandoned: Arc::default(), speed }
    }

    /// The finished key of an encrypted folder, for [`VAULT_KEY`]. Nothing if this one is not encrypted.
    pub async fn vault_key(&self) -> Result<Option<String>> {
        self.rested()?;
        match self.service.as_ref() {
            Service::Vault(vault) => self.remember(vault.key().await).map(Some),
            Service::Crypt(crypt) => self.remember(crypt.key().await).map(Some),
            _ => Ok(None),
        }
    }

    /// Turns an empty folder into an encrypted one, with the password that belongs to this storage.
    pub async fn create_vault(&self) -> Result<()> {
        self.rested()?;
        match self.service.as_ref() {
            Service::Vault(vault) => self.remember(vault.create().await),
            Service::Crypt(crypt) => self.remember(crypt.create().await),
            _ => Err(Error::Password),
        }
    }

    /// Whether all of this works, for somebody who has just typed it. In the format of rclone, an empty folder cannot
    /// tell whether the password is right. Then only a person can.
    pub async fn test(&self) -> Result<()> {
        let Service::Crypt(crypt) = self.service.as_ref() else { return self.list("/").await.map(drop) };
        match self.list("/").await {
            Err(Error::Absent) => Err(Error::NoVault { empty: true }),
            Ok(_) if !crypt.proven() => Err(Error::NoVault { empty: true }),
            answer => answer.map(drop),
        }
    }

    /// Whether a folder moves in one step, with everything in it. Without real folders, every file has to move.
    pub fn moves_folders(&self) -> bool {
        match self.service.as_ref() {
            Service::Dal(service) => service.moves_folders(),
            // Only the entry of the folder moves, and never its content.
            Service::Sftp(_) | Service::Ftp(_) | Service::Smb(_) | Service::Local(_) | Service::Vault(_) => true,
            Service::Crypt(crypt) => crypt.moves_folders(),
        }
    }

    pub fn guard(&self) -> Guard {
        match self.service.as_ref() {
            Service::Dal(service) => service.guard(),
            Service::Sftp(_) | Service::Ftp(_) | Service::Smb(_) | Service::Local(_) => Guard::Look,
            Service::Vault(vault) => vault.guard(),
            Service::Crypt(crypt) => crypt.guard(),
        }
    }

    /// Everything in a folder. Tries once more after a problem with the connection, and only then.
    pub async fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        self.rested()?;
        let ask = async {
            match service!(self, list(folder)) {
                Err(Error::Unreachable(_)) => service!(self, list(folder)),
                answer => answer,
            }
        };
        let answer = tokio::time::timeout(LISTING, ask).await;
        let endless = |_| Err(Error::Unreachable("the list of files has no end".to_owned()));
        let mut entries = self.remember(answer.unwrap_or_else(endless))?;
        entries.iter_mut().for_each(|entry| entry.size = entry.size.min(LARGEST));
        entries.retain(|entry| {
            let age = || age(&entry.name).unwrap_or_default();
            let away = entry.name.starts_with(AWAY);
            let unfinished = !away && entry.name.starts_with(UNFINISHED);
            if unfinished && !entry.folder && age() > ABANDONED {
                let path = format!("{}/{}", folder.trim_end_matches('/'), entry.name);
                self.abandoned.lock().unwrap_or_else(PoisonError::into_inner).push(path);
            }
            !unfinished
                && !(away && age() < LOST)
                && !entry.name.is_empty()
                && entry.name != "."
                && entry.name != ".."
                && !entry.name.contains('/')
        });
        Ok(entries)
    }

    /// One single file or folder.
    pub async fn look(&self, path: &str, folder: bool) -> Result<Entry> {
        self.rested()?;
        let answer = match service!(self, look(path, folder)) {
            Err(Error::Unreachable(_)) => service!(self, look(path, folder)),
            answer => answer,
        };
        self.remember(answer.map(|entry| Entry { size: entry.size.min(LARGEST), ..entry }))
    }

    /// Puts a file onto the server, completely or not at all, and answers with what is there now.
    ///
    /// Is never tried again here: after an error, nobody knows whether the server has the new file.
    pub async fn replace(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<Entry> {
        progress.restart();
        self.rested()?;
        let progress = &progress.within(&self.speed);
        self.remember(service!(self, replace(file, expect, source, progress)))
    }

    /// Never replaces anything.
    pub async fn rename(&self, from: &str, to: &str, folder: bool) -> Result<()> {
        self.rested()?;
        self.remember(service!(self, rename(from, to, folder)))
    }

    /// Only if it is still this version.
    pub async fn delete_file(&self, file: &str, mark: Option<&Mark>) -> Result<()> {
        self.rested()?;
        self.remember(service!(self, delete_file(file, mark)))
    }

    /// Whether the server lets go of everything in this folder. Only network shares have to be asked, as some of them
    /// have links that they do not know themselves.
    pub async fn removable(&self, folder: &str) -> Result<()> {
        self.rested()?;
        match self.service.as_ref() {
            Service::Smb(service) => self.remember(service.removable(folder).await),
            Service::Crypt(service) => service.removable(folder).await,
            _ => Ok(()),
        }
    }

    /// With everything in it. Whoever calls this has looked before.
    pub async fn delete_folder(&self, folder: &str) -> Result<()> {
        self.rested()?;
        self.remember(service!(self, delete_folder(folder)))
    }

    /// It is fine if the folder exists.
    pub async fn create_folder(&self, folder: &str) -> Result<()> {
        self.rested()?;
        self.remember(service!(self, create_folder(folder)))
    }

    /// `None` if the server does not say it.
    pub async fn space(&self) -> Result<Option<Space>> {
        self.rested()?;
        self.remember(match self.service.as_ref() {
            Service::Dal(service) => service.space().await,
            Service::Sftp(service) => service.space().await,
            Service::Smb(service) => service.space().await,
            Service::Local(service) => service.space().await,
            Service::Vault(vault) => vault.space().await,
            Service::Crypt(crypt) => crypt.space().await,
            Service::Ftp(_) => Ok(None),
        })
    }

    fn locks(&self) -> Option<&locks::Locks> {
        match self.service.as_ref() {
            Service::Dal(service) => service.locks(),
            _ => None,
        }
    }

    /// Tells everybody else that this file is open here, or renews that. It ends after [`LOCK_LASTS`]. The answer is the
    /// secret that belongs to the lock, or nothing if the server knows no locks.
    pub async fn lock(&self, file: &str) -> Result<Option<String>> {
        self.rested()?;
        match self.locks() {
            Some(locks) => self.remember(locks.lock(file).await),
            None => Ok(None),
        }
    }

    /// The secret of the lock that this device has now. A save can bring a new one.
    pub fn lock_of(&self, file: &str) -> Option<String> {
        self.locks()?.token(file)
    }

    /// A lock from an earlier start of this program.
    pub fn remember_lock(&self, file: &str, token: &str) {
        if let Some(locks) = self.locks() {
            locks.remember(file, token);
        }
    }

    pub async fn unlock(&self, file: &str) -> Result<()> {
        self.rested()?;
        match self.locks() {
            Some(locks) => self.remember(locks.unlock(file).await),
            None => Ok(()),
        }
    }

    /// The files in a folder that somebody else has open, and who that is, as far as the server knows it.
    pub async fn taken(&self, folder: &str) -> Result<HashMap<String, String>> {
        self.rested()?;
        match self.locks() {
            Some(locks) => self.remember(locks.taken(folder).await),
            None => Ok(HashMap::new()),
        }
    }

    /// Somebody who says from now on when something changes on the server, or nothing if this kind of server has none.
    pub async fn watch(&self) -> Result<Option<Watch>> {
        self.rested()?;
        let found = match self.service.as_ref() {
            Service::Dal(service) => service.watch().await,
            Service::Smb(service) => service.watch().await.map(|ear| Some(ear.into())),
            Service::Vault(vault) => Box::pin(vault.watch()).await,
            Service::Crypt(crypt) => Box::pin(crypt.watch()).await,
            Service::Sftp(_) | Service::Ftp(_) | Service::Local(_) => Ok(None),
        };
        self.remember(found)
    }

    /// Removes unfinished files that were seen while listing and that nobody works on any more.
    pub async fn sweep(&self) {
        let found = std::mem::take(&mut *self.abandoned.lock().unwrap_or_else(PoisonError::into_inner));
        for path in found {
            let _ = service!(self, delete_file(&path, None));
        }
        match self.service.as_ref() {
            Service::Vault(vault) => vault.sweep().await,
            Service::Crypt(crypt) => crypt.sweep().await,
            _ => {}
        }
    }

    fn rested(&self) -> Result<()> {
        let gone = self.gone.lock().unwrap_or_else(PoisonError::into_inner);
        match *gone {
            Some(time) if time.elapsed() < REST => Err(Error::Unreachable("no answer a moment ago".to_owned())),
            _ => Ok(()),
        }
    }

    fn remember<T>(&self, answer: Result<T>) -> Result<T> {
        if matches!(answer, Err(Error::Unreachable(_))) {
            *self.gone.lock().unwrap_or_else(PoisonError::into_inner) = Some(Instant::now());
        }
        answer
    }

    /// A part of a file, piece by piece as it arrives. With a mark, only from this version.
    pub async fn stream(&self, file: &str, range: Range<u64>, mark: Option<&Mark>) -> Result<Pieces> {
        self.part(file, range, mark, None).await
    }

    /// Keeps to the limit for everything that comes from the servers.
    fn slowed(&self, pieces: Pieces) -> Pieces {
        let brake = self.speed.down.clone();
        Box::pin(pieces.then(move |piece| {
            let brake = brake.clone();
            async move {
                if let Ok(piece) = &piece {
                    brake.turn(piece.len(), || {}).await;
                }
                piece
            }
        }))
    }

    /// Earlier versions of a file that the server has kept, the newest first. The one from now is not in the list.
    pub async fn versions(&self, file: &str) -> Result<Vec<Version>> {
        self.rested()?;
        let answer = match self.service.as_ref() {
            Service::Dal(service) => service.versions(file).await,
            Service::Vault(service) => service.versions(file).await,
            Service::Crypt(service) => service.versions(file).await,
            _ => Err(versions::none()),
        };
        self.remember(answer)
    }

    /// The content of one of them.
    pub async fn version(&self, file: &str, version: &Version) -> Result<Pieces> {
        let pieces = match self.service.as_ref() {
            Service::Dal(service) => service.version(file, version).await,
            Service::Vault(service) => service.version(file, version).await,
            Service::Crypt(service) => service.version(file, version).await,
            _ => Err(versions::none()),
        };
        Ok(self.slowed(pieces?))
    }

    /// What was deleted in this location and can come back, the newest first.
    pub async fn trash(&self) -> Result<Trash> {
        self.rested()?;
        let answer = match self.service.as_ref() {
            Service::Dal(service) => service.trash().await,
            _ => Err(Error::NoTrash),
        };
        self.remember(answer)
    }

    /// Puts something from the trash back to where it was, and answers with the path that it has now. Never replaces
    /// anything.
    pub async fn recover(&self, id: &str) -> Result<String> {
        self.rested()?;
        let answer = match self.service.as_ref() {
            Service::Dal(service) => service.recover(id).await,
            _ => Err(Error::NoTrash),
        };
        self.remember(answer)
    }

    /// A name for something that has to leave its place for a moment. A folder that is deleted ends up in the trash of
    /// the server with this name, so there it says what people know it by.
    pub fn away(&self, name: &str) -> String {
        match self.service.as_ref() {
            Service::Dal(service) if service.throws_away() => away_from(name),
            _ => away(),
        }
    }

    /// The same for somebody who knows the size of the file.
    async fn part(&self, file: &str, range: Range<u64>, mark: Option<&Mark>, size: Option<u64>) -> Result<Pieces> {
        let pieces = match self.service.as_ref() {
            Service::Dal(service) => service.stream(file, range, mark).await,
            Service::Sftp(service) => service.stream(file, range, mark).await,
            Service::Ftp(service) => service.stream(file, range, mark).await,
            Service::Smb(service) => service.stream(file, range, mark).await,
            Service::Local(service) => service.stream(file, range, mark).await,
            Service::Vault(service) => service.stream(file, range, mark, size).await,
            Service::Crypt(service) => service.stream(file, range, mark, size).await,
        };
        Ok(self.slowed(pieces?))
    }

    /// A whole file that should have no more than `limit` bytes.
    async fn small(&self, file: &str, limit: u64) -> Result<Bytes> {
        self.rested()?;
        let answer = match self.small_once(file, limit).await {
            Err(Error::Unreachable(_)) => self.small_once(file, limit).await,
            answer => answer,
        };
        self.remember(answer)
    }

    async fn small_once(&self, file: &str, limit: u64) -> Result<Bytes> {
        let mut pieces = match self.service.as_ref() {
            Service::Dal(service) => service.whole(file).await?,
            // This one stops at the end of the file by itself.
            Service::Sftp(service) => service.stream(file, 0..limit + 1, None).await?,
            _ => {
                let size = self.look(file, false).await?.size;
                self.stream(file, 0..size.min(limit + 1), None).await?
            }
        };
        let mut content = BytesMut::new();
        while let Some(piece) = pieces.next().await {
            content.extend_from_slice(&piece?);
            if content.len() as u64 > limit {
                return Err(Error::Damaged);
            }
        }
        Ok(content.freeze())
    }

    /// For a program that jumps around in a file. See [`Reader`].
    pub fn open(&self, file: &str, size: u64, mark: Option<Mark>) -> Reader {
        Reader::new(self.clone(), file.to_owned(), size, mark)
    }
}

/// Something that nobody else uses, and that begins with the time.
fn unique() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    let time = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{time:x}-{:x}-{count}", std::process::id())
}

/// A name next to this file for what is not complete yet.
fn beside(file: &str) -> String {
    let folder = file.rsplit_once('/').map_or("", |(folder, _)| folder);
    format!("{folder}/{UNFINISHED}{}", unique())
}

/// A name for something that has to leave its place for a moment.
pub fn away() -> String {
    format!("{AWAY}{}", unique())
}

/// The same with the old name at the end, if there is room for it.
fn away_from(name: &str) -> String {
    let away = away();
    if away.len() + name.len() < LONG { format!("{away}-{name}") } else { away }
}

fn too_many() -> Error {
    Error::Refused("there are too many files in one folder".to_owned())
}

/// Nothing for a time that a broken server has made up and that no clock can show.
fn moment(seconds: u64) -> Option<SystemTime> {
    UNIX_EPOCH.checked_add(Duration::from_secs(seconds))
}

/// How long ago Mountli chose this name. The time of the file itself says something else: when a person changed it.
fn age(name: &str) -> Option<Duration> {
    // Only the one that left its place may have its old name at the end.
    let (name, most) = match name.strip_prefix(AWAY) {
        Some(name) => (name, 4),
        None => (name.strip_prefix(UNFINISHED)?, 3),
    };
    let parts: Vec<_> = name.splitn(4, '-').collect();
    let time = parts.first().filter(|_| (3..=most).contains(&parts.len()))?;
    let time = u64::from_str_radix(time, 16).ok()?;
    (UNIX_EPOCH + Duration::from_nanos(time)).elapsed().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_time_that_cannot_be_is_no_time() {
        assert_eq!(moment(1), Some(UNIX_EPOCH + Duration::from_secs(1)));
        assert_eq!(moment(u64::MAX), None);
    }

    #[test]
    fn a_name_for_a_moment_says_how_old_it_is() {
        let young = |name: &str| age(name).is_some_and(|age| age < LOST);
        for name in [away(), away_from("Trip"), away_from("Trip - 1 - 2"), beside("/Letter.txt")[1..].to_owned()] {
            assert!(young(&name), "{name}");
        }
        // Nobody may take the file of a person for one that is not complete.
        for other in ["Letter.txt", ".mountli-1-2", ".mountli-1-2-3-4", ".mountli-away-1"] {
            assert_eq!(age(other), None, "{other}");
        }
    }

    #[test]
    fn a_long_name_does_not_get_longer_than_a_server_allows() {
        let long = "ä".repeat(110);
        assert!(!away_from(&long).contains('ä'));
        assert!(away_from(&long[..180]).ends_with("ää"));
        assert!(away_from(&long[..200]).len() < LONG);
    }
}
