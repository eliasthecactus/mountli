//! Servers that are reached with SSH.

use std::{
    ops::Range,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt, stream};
use russh::{
    Disconnect,
    client::{self, AuthResult, KeyboardInteractiveAuthResponse},
    keys::{HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate, decode_secret_key},
};
use russh_sftp::{
    client::{RawSftpSession, error::Error as SftpError},
    extensions,
    protocol::{FileAttributes, OpenFlags, StatusCode},
};
use tokio::sync::{Mutex, Semaphore};

use crate::{
    Entry, Error, Expect, MOST, Mark, PATIENCE, Pieces, Progress, Result, Secrets, Source, Space, Target, beside,
    too_many,
};

/// Every server answers questions of this size completely.
const PIECE: u64 = 32 * 1024;
/// Questions on the way at the same time. Without this, a distant server would be slow even on a fast line.
const AT_ONCE: usize = 48;
/// Most servers allow ten channels in one connection.
const TRANSFERS: usize = 6;

pub struct Sftp {
    host: String,
    port: u16,
    user: String,
    folder: String,
    /// The key of the server that a person has accepted.
    fingerprint: String,
    secrets: Secrets,
    connection: Mutex<Option<Arc<Connection>>>,
    transfers: Arc<Semaphore>,
}

impl std::fmt::Debug for Sftp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Sftp")
    }
}

struct Connection {
    handle: client::Handle<Check>,
    /// For everything that is not a transfer.
    session: Arc<RawSftpSession>,
    /// The folder on the server that is shown.
    base: String,
    /// Whether a file can take the place of another in one step.
    swaps: bool,
    space: bool,
}

/// Compares the key of the server.
struct Check {
    known: String,
    shown: Arc<std::sync::Mutex<Option<String>>>,
}

impl client::Handler for Check {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> std::result::Result<bool, Self::Error> {
        let fingerprint = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.fingerprint(HashAlg::Sha256),
            PublicKeyOrCertificate::Certificate(certificate) => certificate.public_key().fingerprint(HashAlg::Sha256),
        };
        let fingerprint = fingerprint.to_string();
        let known = fingerprint == self.known;
        *self.shown.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fingerprint);
        Ok(known)
    }
}

impl From<SftpError> for Error {
    fn from(error: SftpError) -> Self {
        match error {
            SftpError::Status(status) => match status.status_code {
                StatusCode::NoSuchFile => Self::Absent,
                StatusCode::NoConnection | StatusCode::ConnectionLost => Self::Unreachable(status.error_message),
                _ => Self::Refused(status.error_message),
            },
            error => Self::Unreachable(error.to_string()),
        }
    }
}

impl From<russh::Error> for Error {
    fn from(error: russh::Error) -> Self {
        Self::Unreachable(error.to_string())
    }
}

impl Sftp {
    pub fn new(target: &Target, secrets: &Secrets) -> Result<Self> {
        let (host, port) = target.host(22)?;
        Ok(Self {
            host,
            port,
            user: target.need("user")?.to_owned(),
            folder: target.get("folder").to_owned(),
            fingerprint: target.get("fingerprint").to_owned(),
            secrets: secrets.clone(),
            connection: Mutex::default(),
            transfers: Arc::new(Semaphore::new(TRANSFERS)),
        })
    }

    async fn connection(&self) -> Result<Arc<Connection>> {
        let mut connection = self.connection.lock().await;
        if let Some(connection) = connection.as_ref().filter(|connection| !connection.handle.is_closed()) {
            return Ok(connection.clone());
        }
        let new = tokio::time::timeout(PATIENCE, self.connect());
        let new = Arc::new(new.await.map_err(|_| Error::Unreachable("no answer".to_owned()))??);
        *connection = Some(new.clone());
        Ok(new)
    }

    /// The next question makes a new connection.
    async fn forget(&self, old: &Arc<Connection>) {
        let mut connection = self.connection.lock().await;
        if connection.as_ref().is_some_and(|current| Arc::ptr_eq(current, old)) {
            *connection = None;
            let _ = old.handle.disconnect(Disconnect::ByApplication, "", "").await;
        }
    }

    async fn connect(&self) -> Result<Connection> {
        let mut config = client::Config::default();
        config.keepalive_interval = Some(Duration::from_secs(10));
        config.keepalive_max = 2;
        config.nodelay = true;
        config.window_size = 4 << 20;
        let shown = Arc::default();
        let check = Check { known: self.fingerprint.clone(), shown: Arc::clone(&shown) };
        let connected = client::connect(Arc::new(config), (self.host.as_str(), self.port), check).await;
        let mut handle = connected.map_err(|error| {
            let shown = shown.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
            // Nothing was sent to a server that is not the right one.
            match (error, shown) {
                (russh::Error::UnknownKey, Some(fingerprint)) => Error::Fingerprint(fingerprint),
                (error, _) => error.into(),
            }
        })?;
        self.login(&mut handle).await?;
        let session = channel(&handle).await?;
        let version = session.init().await?;
        let has = |name: &str| version.extensions.contains_key(name);
        let (swaps, space) = (has(extensions::POSIX_RENAME), has(extensions::STATVFS));
        let start = if self.folder.is_empty() { "." } else { self.folder.as_str() };
        let found = session.realpath(start).await?;
        let base = found.files.first().map(|file| file.filename.to_string()).unwrap_or_default();
        let base = base.trim_end_matches('/').to_owned();
        Ok(Connection { handle, session, base, swaps, space })
    }

    async fn login(&self, handle: &mut client::Handle<Check>) -> Result<()> {
        let (password, key) = (self.secrets.get("password"), self.secrets.get("key"));
        if !key.is_empty() {
            let passphrase = Some(self.secrets.get("passphrase")).filter(|phrase| !phrase.is_empty());
            let key = decode_secret_key(key, passphrase)
                .map_err(|error| Error::Address(format!("the key cannot be read: {error}")))?;
            // Old servers only know an old way to sign with this kind of key. Mountli never uses it on its own.
            let hash = handle.best_supported_rsa_hash().await?.flatten().or(Some(HashAlg::Sha256));
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
            if matches!(handle.authenticate_publickey(&self.user, key).await?, AuthResult::Success) {
                return Ok(());
            }
        }
        if password.is_empty() {
            return match handle.authenticate_none(&self.user).await? {
                AuthResult::Success => Ok(()),
                AuthResult::Failure { .. } => Err(Error::Login),
            };
        }
        if matches!(handle.authenticate_password(&self.user, password).await?, AuthResult::Success) {
            return Ok(());
        }
        // Many servers ask for the password as if they were talking to a person.
        let mut answer = handle.authenticate_keyboard_interactive_start(&self.user, None::<String>).await?;
        for _ in 0..3 {
            match answer {
                KeyboardInteractiveAuthResponse::Success => return Ok(()),
                KeyboardInteractiveAuthResponse::Failure { .. } => break,
                KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                    let answers = prompts.iter().map(|_| password.to_owned()).collect();
                    answer = handle.authenticate_keyboard_interactive_respond(answers).await?;
                }
            }
        }
        Err(Error::Login)
    }

    /// Ends the connection after an error that is about the connection.
    async fn after<T>(&self, connection: &Arc<Connection>, answer: Result<T>) -> Result<T> {
        if matches!(answer, Err(Error::Unreachable(_))) {
            self.forget(connection).await;
        }
        answer
    }

    pub async fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        let connection = self.connection().await?;
        let answer = connection.list(&connection.path(folder)).await;
        self.after(&connection, answer).await
    }

    pub async fn look(&self, path: &str, folder: bool) -> Result<Entry> {
        let connection = self.connection().await?;
        let answer = connection.look(path, folder).await;
        self.after(&connection, answer).await
    }

    pub async fn stream(&self, file: &str, range: Range<u64>, mark: Option<&Mark>) -> Result<Pieces> {
        let connection = self.connection().await?;
        let answer = self.stream_with(&connection, file, range, mark).await;
        self.after(&connection, answer).await
    }

    async fn stream_with(
        &self,
        connection: &Arc<Connection>,
        file: &str,
        range: Range<u64>,
        mark: Option<&Mark>,
    ) -> Result<Pieces> {
        let permit = self.transfers.clone().acquire_owned().await.map_err(|error| Error::Here(error.to_string()))?;
        let session = channel(&connection.handle).await?;
        session.init().await?;
        let handle = session.open(connection.path(file), OpenFlags::READ, FileAttributes::empty()).await?.handle;
        let about = session.fstat(handle.clone()).await?.attrs;
        if let Some(mark) = mark {
            Expect::Same(mark.clone()).check(Ok(entry("", &about)))?;
        }
        let end = range.end.min(about.size.unwrap_or(range.end));
        let starts = (range.start..end).step_by(PIECE as usize);
        let session = Arc::new(Transfer { session, _permit: permit });
        let pieces = stream::iter(starts).map(move |start| {
            let (session, handle) = (session.clone(), handle.clone());
            async move {
                let wanted = (end - start).min(PIECE) as usize;
                let mut found = Vec::new();
                while found.len() < wanted {
                    let at = start + found.len() as u64;
                    let data = session.session.read(handle.clone(), at, (wanted - found.len()) as u32).await?.data;
                    if data.is_empty() {
                        return Err(Error::Changed);
                    }
                    if found.is_empty() { found = data } else { found.extend_from_slice(&data) }
                }
                Ok(Bytes::from(found))
            }
        });
        Ok(pieces.buffered(AT_ONCE).boxed())
    }

    pub async fn replace(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<Entry> {
        let connection = self.connection().await?;
        let answer = self.replace_with(&connection, file, expect, source, progress).await;
        self.after(&connection, answer).await
    }

    async fn replace_with(
        &self,
        connection: &Arc<Connection>,
        file: &str,
        expect: &Expect,
        source: &Source,
        progress: &Progress,
    ) -> Result<Entry> {
        expect.check(connection.look(file, false).await)?;
        let _permit = self.transfers.acquire().await.map_err(|error| Error::Here(error.to_string()))?;
        // A link stays a link, and the file behind it is replaced.
        let target = connection.behind(&connection.path(file)).await?;
        let new = beside(&target);
        let result = async {
            connection.send(&new, &target, source, progress).await?;
            expect.check(connection.look(file, false).await)?;
            connection.swap(&new, &target).await
        };
        let result = result.await;
        if result.is_err() {
            let _ = connection.session.remove(new).await;
        }
        result?;
        let entry = connection.look(file, false).await?;
        if entry.size != source.size() {
            return Err(Error::Unreachable("the file did not arrive completely".to_owned()));
        }
        Ok(entry)
    }

    pub async fn rename(&self, from: &str, to: &str, _: bool) -> Result<()> {
        let connection = self.connection().await?;
        let answer = async {
            // The plain way never replaces anything, but not every server keeps to that.
            match connection.session.lstat(connection.path(to)).await.map_err(Error::from) {
                Err(Error::Absent) => {}
                Ok(_) => return Err(Error::Exists),
                Err(error) => return Err(error),
            }
            connection.session.rename(connection.path(from), connection.path(to)).await?;
            Ok(())
        };
        let answer = answer.await;
        self.after(&connection, answer).await
    }

    pub async fn delete_file(&self, file: &str, mark: Option<&Mark>) -> Result<()> {
        let connection = self.connection().await?;
        let answer = async {
            if let Some(mark) = mark {
                Expect::Same(mark.clone()).check(connection.look(file, false).await)?;
            }
            connection.session.remove(connection.path(file)).await?;
            Ok(())
        };
        let answer = answer.await;
        self.after(&connection, answer).await
    }

    pub async fn delete_folder(&self, folder: &str) -> Result<()> {
        let connection = self.connection().await?;
        let answer = connection.delete_folder(connection.path(folder)).await;
        self.after(&connection, answer).await
    }

    pub async fn create_folder(&self, folder: &str) -> Result<()> {
        let connection = self.connection().await?;
        let answer = async {
            match connection.session.mkdir(connection.path(folder), FileAttributes::empty()).await {
                Ok(_) => Ok(()),
                // There is no answer that says "it exists".
                Err(error) => connection.look(folder, true).await.map(|_| ()).map_err(|_| error.into()),
            }
        };
        let answer = answer.await;
        self.after(&connection, answer).await
    }

    pub async fn space(&self) -> Result<Option<Space>> {
        let connection = self.connection().await?;
        if !connection.space {
            return Ok(None);
        }
        let answer = connection.session.statvfs(connection.path("/")).await.map_err(Error::from);
        let found = self.after(&connection, answer).await?;
        Ok(Some(Space { free: found.blocks_avail * found.fragment_size, total: found.blocks * found.fragment_size }))
    }
}

/// A channel of its own for one file, so that a big file does not hold up a listing.
struct Transfer {
    session: Arc<RawSftpSession>,
    _permit: tokio::sync::OwnedSemaphorePermit,
}

impl Drop for Transfer {
    fn drop(&mut self) {
        let _ = self.session.close_session();
    }
}

async fn channel(handle: &client::Handle<Check>) -> Result<Arc<RawSftpSession>> {
    let channel = handle.channel_open_session().await?;
    channel.request_subsystem(true, "sftp").await?;
    let session = RawSftpSession::new(channel.into_stream());
    session.set_timeout(PATIENCE.as_secs());
    Ok(Arc::new(session))
}

fn entry(name: &str, about: &FileAttributes) -> Entry {
    let modified = about.mtime.map(|time| UNIX_EPOCH + Duration::from_secs(time.into()));
    let (folder, size) = (about.file_type().is_dir(), about.size.unwrap_or(0));
    Entry {
        name: name.to_owned(),
        folder,
        size: if folder { 0 } else { size },
        modified,
        mark: (!folder).then(|| Mark::time(size, modified)),
    }
}

fn seconds(time: SystemTime) -> Option<u32> {
    time.duration_since(UNIX_EPOCH).ok()?.as_secs().try_into().ok()
}

impl Connection {
    fn path(&self, path: &str) -> String {
        match format!("{}/{}", self.base, path.trim_matches('/')) {
            path if path.len() > 1 => path.trim_end_matches('/').to_owned(),
            path => path,
        }
    }

    async fn entries(&self, folder: &str) -> Result<Vec<(String, FileAttributes)>> {
        let handle = self.session.opendir(folder).await?.handle;
        let mut found = Vec::new();
        let result = loop {
            match self.session.readdir(handle.clone()).await {
                Ok(_) if found.len() > MOST => break Err(too_many()),
                Ok(names) => found.extend(names.files.into_iter().map(|file| (file.filename.to_string(), file.attrs))),
                Err(SftpError::Status(status)) if status.status_code == StatusCode::Eof => break Ok(()),
                Err(error) => break Err(error.into()),
            }
        };
        let _ = self.session.close(handle).await;
        found.retain(|(name, _)| name != "." && name != "..");
        result.map(|()| found)
    }

    /// The way to it without any links.
    async fn real(&self, path: &str) -> Option<String> {
        self.session.realpath(path).await.ok()?.files.into_iter().next().map(|found| found.filename.to_string())
    }

    /// Whether this link leads back to one of the folders on the way to it, or above them. Then there would be folders
    /// without end.
    async fn turns_back(&self, folder: &str, link: &str) -> bool {
        let Some(target) = self.real(link).await else { return false };
        let target = format!("{}/", target.trim_end_matches('/'));
        let mut way = Some(folder.trim_end_matches('/'));
        while let Some(folder) = way {
            let real = self.real(if folder.is_empty() { "/" } else { folder }).await;
            if real.is_some_and(|real| format!("{}/", real.trim_end_matches('/')).starts_with(&target)) {
                return true;
            }
            way = folder.rsplit_once('/').map(|(above, _)| above);
        }
        false
    }

    async fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        let found = stream::iter(self.entries(folder).await?).map(|(name, about)| async move {
            if !about.file_type().is_symlink() {
                return Ok(Some((name, about)));
            }
            let link = format!("{}/{name}", folder.trim_end_matches('/'));
            match self.session.stat(link.as_str()).await.map_err(Error::from) {
                Ok(behind) if behind.attrs.file_type().is_dir() && self.turns_back(folder, &link).await => Ok(None),
                Ok(behind) => Ok(Some((name, behind.attrs))),
                Err(error @ Error::Unreachable(_)) => Err(error),
                // The link leads nowhere.
                Err(_) => Ok(None),
            }
        });
        let found: Vec<_> = found.buffered(AT_ONCE).try_collect().await?;
        // Devices and the like are nothing that could be opened.
        let usual = |about: &FileAttributes| about.file_type().is_dir() || about.file_type().is_file();
        Ok(found.iter().flatten().filter(|(_, about)| usual(about)).map(|(name, about)| entry(name, about)).collect())
    }

    async fn look(&self, path: &str, folder: bool) -> Result<Entry> {
        let about = self.session.stat(self.path(path)).await?.attrs;
        let found = entry(path.trim_end_matches('/').rsplit('/').next().unwrap_or(path), &about);
        if found.folder == folder { Ok(found) } else { Err(Error::Absent) }
    }

    async fn behind(&self, path: &str) -> Result<String> {
        match self.session.lstat(path).await.map_err(Error::from) {
            Ok(about) if about.attrs.file_type().is_symlink() => {
                let found = self.session.realpath(path).await?;
                found.files.first().map(|file| file.filename.to_string()).ok_or(Error::Absent)
            }
            Ok(_) | Err(Error::Absent) => Ok(path.to_owned()),
            Err(error) => Err(error),
        }
    }

    async fn send(&self, new: &str, old: &str, source: &Source, progress: &Progress) -> Result<()> {
        let session = channel(&self.handle).await?;
        session.init().await?;
        let result = self.send_with(&session, new, old, source, progress).await;
        let _ = session.close_session();
        result
    }

    async fn send_with(
        &self,
        session: &RawSftpSession,
        new: &str,
        old: &str,
        source: &Source,
        progress: &Progress,
    ) -> Result<()> {
        // Who may open the file, and whether it is a program, stays as it was.
        let rights =
            self.session.stat(old).await.ok().and_then(|about| about.attrs.permissions).map(|bits| bits & 0o7777);
        let flags = OpenFlags::WRITE | OpenFlags::CREATE | OpenFlags::EXCLUDE;
        let handle = session.open(new, flags, FileAttributes::empty()).await?.handle;
        let starts = (0..source.size()).step_by(PIECE as usize);
        let sent = stream::iter(starts).map(|start| {
            let handle = handle.clone();
            async move {
                let end = (start + PIECE).min(source.size());
                progress.turn((end - start) as usize, || {}).await;
                session.write(handle, start, source.content()[start as usize..end as usize].to_vec()).await?;
                progress.add(end - start);
                Ok::<_, Error>(())
            }
        });
        sent.buffer_unordered(AT_ONCE).try_collect::<()>().await?;
        let size = session.fstat(handle.clone()).await?.attrs.size;
        let time = source.modified.and_then(seconds);
        let about = FileAttributes { permissions: rights, atime: time, mtime: time, ..FileAttributes::empty() };
        if !(rights.is_none() && time.is_none()) {
            // Not every server allows this, and the content matters more.
            let _ = session.fsetstat(handle.clone(), about).await;
        }
        // Some servers say only here that the disk is full.
        session.close(handle).await?;
        if size.is_some_and(|size| size != source.size()) {
            return Err(Error::Full);
        }
        Ok(())
    }

    async fn swap(&self, new: &str, file: &str) -> Result<()> {
        if self.swaps {
            self.session.posix_rename(new, file).await?;
            return Ok(());
        }
        let there = match self.session.lstat(file).await.map_err(Error::from) {
            Ok(_) => true,
            Err(Error::Absent) => false,
            Err(error) => return Err(error),
        };
        if !there {
            self.session.rename(new, file).await?;
            return Ok(());
        }
        // The old one steps aside first. If the new one cannot take its place, it comes back.
        let old = beside(file);
        self.session.rename(file, old.as_str()).await?;
        if let Err(error) = self.session.rename(new, file).await {
            self.session.rename(old, file).await?;
            return Err(error.into());
        }
        let _ = self.session.remove(old).await;
        Ok(())
    }

    async fn delete_folder(&self, folder: String) -> Result<()> {
        // Without calling itself: a folder can be deeper than the memory of a small device allows.
        let mut waiting = vec![(folder, false)];
        while let Some((folder, empty)) = waiting.pop() {
            if empty {
                self.session.rmdir(folder).await?;
                continue;
            }
            // Only the sign of a link goes, and never what it points to. Somebody can have put it there just now.
            if self.session.lstat(folder.as_str()).await?.attrs.file_type().is_symlink() {
                self.session.remove(folder).await?;
                continue;
            }
            waiting.push((folder.clone(), true));
            for (name, about) in self.entries(&folder).await? {
                let path = format!("{folder}/{name}");
                if about.file_type().is_dir() {
                    waiting.push((path, false));
                } else {
                    self.session.remove(path).await?;
                }
            }
        }
        Ok(())
    }
}
