//! Shared folders of a NAS, of Windows and of Samba.

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    sync::{Arc, PoisonError},
};

use bytes::Bytes;
use futures_util::{
    FutureExt, StreamExt,
    future::{self, BoxFuture, Either},
    stream,
};
use smb2::{
    ClientConfig, DirectoryEntry, ErrorKind, FileTimes, RenameOptions, ReparseTag, SmbClient, Tree,
    client::{Connection, FileNotifyEvent, ListOptions, Watcher, stream::FileReader},
    pack::FileTime,
    types::{flags::FileAttributes, status::NtStatus},
};
use tokio::sync::{Mutex, OnceCell};

use crate::{
    Entry, Error, Expect, MOST, Mark, PATIENCE, Pieces, Progress, Result, Secrets, Source, Space, Target, away, beside,
    too_many,
    watch::{Heard, folders},
};

/// Every server answers questions of this size completely.
const PIECE: u64 = 256 * 1024;
/// Questions on the way at the same time. Together with the size, this is what one open file needs in memory.
const AT_ONCE: usize = 8;
/// A file can carry small things beside its content, such as the coloured tags of Finder. Nothing bigger is copied.
const BESIDE: u64 = 1024 * 1024;

pub struct Smb {
    config: ClientConfig,
    share: String,
    folder: String,
    connection: Mutex<State>,
}

#[derive(Default)]
struct State {
    current: Option<Arc<Share>>,
    /// The server closes what this session still had open as soon as the next one begins.
    last: Option<smb2::types::SessionId>,
}

/// One connection, which carries everything at the same time.
struct Share {
    client: SmbClient,
    tree: Arc<Tree>,
    connection: Connection,
    /// The folder in it that is shown.
    base: String,
}

impl std::fmt::Debug for Smb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Smb")
    }
}

impl From<smb2::Error> for Error {
    fn from(error: smb2::Error) -> Self {
        // The texts of the errors can contain names, so none of them is passed on.
        let refused = |why: &str| Self::Refused(why.to_owned());
        match error.kind() {
            ErrorKind::NotFound | ErrorKind::IsADirectory | ErrorKind::NotADirectory => Self::Absent,
            ErrorKind::AlreadyExists => Self::Exists,
            ErrorKind::AuthRequired | ErrorKind::GuestSessionRefused => Self::Login,
            ErrorKind::DiskFull => Self::Full,
            ErrorKind::AccessDenied | ErrorKind::SigningRequired => refused("no permission"),
            ErrorKind::SharingViolation => Self::Locked(String::new()),
            ErrorKind::InvalidName => refused("the server does not allow this name"),
            ErrorKind::DfsReferral | ErrorKind::DfsTargetNotAllowed => refused("this folder is on another server"),
            ErrorKind::NegotiateValidationFailed => refused("somebody changed the connection on its way"),
            ErrorKind::Unsupported => refused("the server cannot do this"),
            // Somebody deleted it, and somebody else still reads it.
            _ if error.status() == Some(NtStatus::DELETE_PENDING) => Self::Absent,
            // An answer about this one file, and the server is well.
            ErrorKind::Other if error.status().is_some() && !error.is_retryable() => {
                Self::Refused(format!("{:?}", error.status().unwrap_or(NtStatus::SUCCESS)))
            }
            // Everything unknown counts as a server that is gone, never as a file that is gone.
            kind => Self::Unreachable(format!("{kind:?}")),
        }
    }
}

impl Smb {
    pub fn new(target: &Target, secrets: &Secrets) -> Result<Self> {
        let (host, port) = target.host(445)?;
        // `\\nas\photos` and `photos/holidays` are both things that people paste.
        let share = target.get("share").replace('\\', "/");
        let (share, folder) = share.trim_matches('/').split_once('/').unwrap_or((share.trim_matches('/'), ""));
        let inside = target.get("folder").replace('\\', "/");
        let folder = format!("{folder}/{inside}");
        let folder = folder.split('/').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("/");
        let (domain, user) = match target.get("user").split_once('\\') {
            Some((domain, user)) => (domain, user),
            None => (target.get("domain"), target.get("user")),
        };
        let host = if host.contains(':') { format!("[{host}]") } else { host };
        let config = ClientConfig {
            addr: format!("{host}:{port}"),
            timeout: PATIENCE,
            username: user.to_owned(),
            password: secrets.get("password").to_owned(),
            domain: domain.to_owned(),
            require_encryption: target.get("encryption") == "always",
            // Twice as long as others get: a NAS may have to start its disks first.
            response_timeout: Some(PATIENCE * 2),
            ..ClientConfig::default()
        };
        Ok(Self { config, share: share.to_owned(), folder, connection: Mutex::default() })
    }

    async fn share(&self) -> Result<Arc<Share>> {
        let mut state = self.connection.lock().await;
        if let Some(share) = state.current.as_ref().filter(|share| !share.connection.is_disconnected()) {
            return Ok(share.clone());
        }
        if let Some(old) = state.current.take() {
            state.last = Some(old.client.session_id());
        }
        let share = Arc::new(self.connect(state.last).await?);
        state.last = None;
        state.current = Some(share.clone());
        Ok(share)
    }

    async fn connect(&self, last: Option<smb2::types::SessionId>) -> Result<Share> {
        let config = ClientConfig { previous_session_id: last, ..self.config.clone() };
        let mut client = SmbClient::connect(config).await?;
        let found = if self.share.is_empty() {
            Err(Error::Absent)
        } else {
            client.connect_share(&self.share).await.map_err(Error::from)
        };
        let (mut tree, mut base) = match found {
            Ok(tree) => (tree, self.folder.clone()),
            Err(Error::Absent) => return Err(Self::choose(&mut client).await),
            Err(error) => return Err(error),
        };
        // In companies, a folder can be a sign that points to another server. Everything below it is there.
        if let Some(link) = client.resolve_dfs_link(&tree, &base).await? {
            (tree, base) = (link.tree, link.path);
        }
        let connection = client.connection_for(&tree)?;
        Ok(Share { client, tree: Arc::new(tree), connection, base })
    }

    /// Nobody knows all names by heart, so the answer contains them.
    async fn choose(client: &mut SmbClient) -> Error {
        let shares = client.list_shares().await.unwrap_or_default();
        let names = shares.into_iter().map(|share| share.name).collect::<Vec<_>>().join(", ");
        Error::Address(match names.as_str() {
            "" => "the server has no shared folder with this name".to_owned(),
            names => format!("name one of the shared folders of this server: {names}"),
        })
    }

    /// Ends the connection after an error that is about the connection. The next question makes a new one.
    async fn after<T>(&self, share: &Arc<Share>, answer: Result<T>) -> Result<T> {
        if matches!(answer, Err(Error::Unreachable(_))) {
            let mut state = self.connection.lock().await;
            if state.current.as_ref().is_some_and(|current| Arc::ptr_eq(current, share)) {
                state.current = None;
                state.last = Some(share.client.session_id());
                share.connection.mark_dead();
            }
        }
        answer
    }

    pub async fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        let share = self.share().await?;
        let answer = share.list(folder).await;
        self.after(&share, answer).await
    }

    pub async fn look(&self, path: &str, folder: bool) -> Result<Entry> {
        let share = self.share().await?;
        let answer = share.look(path, folder).await;
        self.after(&share, answer).await
    }

    pub async fn stream(&self, file: &str, range: Range<u64>, mark: Option<&Mark>) -> Result<Pieces> {
        let share = self.share().await?;
        let answer = share.stream(file, range, mark).await;
        self.after(&share, answer).await
    }

    pub async fn replace(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<Entry> {
        let share = self.share().await?;
        let answer = share.replace(file, expect, source, progress).await;
        self.after(&share, answer).await
    }

    pub async fn rename(&self, from: &str, to: &str, folder: bool) -> Result<()> {
        let share = self.share().await?;
        let (from, to) = (share.path(from), share.path(to));
        let answer = async {
            // Instead of a link that it does not know, a server would move what it leads to.
            if folder {
                share.way_to(&from).await?;
            } else if share.place_of(&from).await? == Place::Elsewhere {
                return Err(only_there());
            }
            // The server itself refuses a name that is taken.
            Ok(share.tree.rename(&mut share.connection(), &from, &to).await?)
        };
        let answer = answer.await;
        self.after(&share, answer).await
    }

    pub async fn delete_file(&self, file: &str, mark: Option<&Mark>) -> Result<()> {
        let share = self.share().await?;
        let answer = async {
            if let Some(mark) = mark {
                Expect::Same(mark.clone()).check(share.look(file, false).await)?;
            }
            share.delete(&share.path(file)).await
        };
        let answer = answer.await;
        self.after(&share, answer).await
    }

    pub async fn removable(&self, folder: &str) -> Result<()> {
        let share = self.share().await?;
        let folder = share.path(folder);
        let answer = async {
            match share.way_to(&folder).await? {
                Some(way) => share.look_through(&folder, way).await,
                None => Ok(()),
            }
        };
        let answer = answer.await;
        self.after(&share, answer).await
    }

    pub async fn delete_folder(&self, folder: &str) -> Result<()> {
        let share = self.share().await?;
        let answer = share.delete_folder(share.path(folder)).await;
        self.after(&share, answer).await
    }

    pub async fn create_folder(&self, folder: &str) -> Result<()> {
        let share = self.share().await?;
        let answer = match share.tree.create_directory(&mut share.connection(), &share.path(folder)).await {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => match share.look(folder, true).await {
                Err(Error::Absent) => Err(Error::Exists),
                answer => answer.map(|_| ()),
            },
            Err(error) => Err(error.into()),
        };
        self.after(&share, answer).await
    }

    pub async fn watch(&self) -> Result<Ear> {
        let share = self.share().await?;
        let answer = share.tree.watch(&mut share.connection(), &share.base, true).await.map_err(Error::from);
        let mut next = listen(self.after(&share, answer).await?);
        // The server only begins to listen with the first question, and that one leaves when somebody waits for it. What
        // others do until then would be lost.
        // Once the second question is answered, the server has got the first one as well.
        let mut connection = share.connection();
        let (early, arrived) = match future::select(&mut next, share.tree.fs_info(&mut connection).boxed()).await {
            Either::Left((early, second)) => (Some(early), second.await),
            Either::Right((arrived, _)) => (None, arrived),
        };
        self.after(&share, arrived.map_err(Error::from)).await?;
        Ok(Ear { next: early.map_or(next, |early| future::ready(early).boxed()) })
    }

    pub async fn space(&self) -> Result<Option<Space>> {
        let share = self.share().await?;
        let answer = share.tree.fs_info(&mut share.connection()).await.map_err(Error::from);
        let found = self.after(&share, answer).await?;
        Ok(Some(Space { free: found.free_bytes, total: found.total_bytes }))
    }
}

/// Hears what happens in the folder of a location.
pub struct Ear {
    /// The question that is on its way, and who asks the next one. It goes on if somebody stops waiting for it.
    next: BoxFuture<'static, (Watcher, smb2::Result<Vec<FileNotifyEvent>>)>,
}

fn listen(mut watcher: Watcher) -> BoxFuture<'static, (Watcher, smb2::Result<Vec<FileNotifyEvent>>)> {
    async move {
        let answer = watcher.next_events().await;
        (watcher, answer)
    }
    .boxed()
}

impl Ear {
    pub async fn next(&mut self) -> Result<Heard> {
        loop {
            let (watcher, answer) = (&mut self.next).await;
            self.next = listen(watcher);
            let events = match answer {
                Ok(events) => events,
                // So much has happened that it does not fit into an answer.
                Err(error) if error.status() == Some(NtStatus::NOTIFY_ENUM_DIR) => return Ok(Heard::Somewhere),
                Err(error) => return Err(error.into()),
            };
            let paths: Vec<_> = events.iter().map(|event| event.filename.replace('\\', "/")).collect();
            let found = folders(paths.iter().map(String::as_str));
            if !found.is_empty() {
                return Ok(Heard::Folders(found));
            }
        }
    }
}

fn entry(name: &str, folder: bool, size: u64, modified: FileTime) -> Entry {
    // Windows itself does not know times after this one.
    let modified = Some(modified).filter(|time| time.0 <= i64::MAX as u64).and_then(FileTime::to_system_time);
    Entry {
        name: name.to_owned(),
        folder,
        size: if folder { 0 } else { size },
        modified,
        mark: (!folder).then(|| Mark::time(size, modified)),
    }
}

impl Share {
    /// Everything on one connection happens at the same time. A clone is only another handle for it.
    fn connection(&self) -> Connection {
        self.connection.clone()
    }

    fn path(&self, path: &str) -> String {
        format!("{}/{}", self.base, path.trim_matches('/')).trim_matches('/').to_owned()
    }

    /// Servers also name the folder itself and the one above it. Whoever follows those leaves the folder, and could
    /// delete something else.
    async fn entries(&self, folder: &str) -> Result<Vec<DirectoryEntry>> {
        let mut found = self.everything(folder, ListOptions::new()).await?;
        found.retain(is_inside);
        Ok(found)
    }

    async fn everything(&self, folder: &str, options: ListOptions) -> Result<Vec<DirectoryEntry>> {
        let mut reader = self.tree.open_directory_reader_with(self.connection(), folder, options).await?;
        let mut found = Vec::new();
        while let Some(more) = reader.next_batch().await? {
            if found.len() > MOST {
                let _ = reader.close().await;
                return Err(too_many());
            }
            found.extend(more);
        }
        Ok(found)
    }

    async fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        let found = self.entries(&self.path(folder)).await?;
        // Windows follows a junction, but it expects everybody to find the way behind a symbolic link by themselves.
        let closed = |found: &DirectoryEntry| !found.is_directory || found.reparse_tag == Some(ReparseTag::SYMLINK);
        // Windows marks its own things this way, such as the recycle bin of a disk, and no program shows them.
        let own = |bits: FileAttributes| bits.contains(FileAttributes::HIDDEN) && bits.contains(FileAttributes::SYSTEM);
        Ok(found
            .into_iter()
            .filter(|found| !own(found.attributes) && !(found.is_link() && closed(found)))
            .map(|found| entry(&found.name, found.is_directory, found.size, found.modified))
            .collect())
    }

    async fn look(&self, path: &str, folder: bool) -> Result<Entry> {
        let path = &self.path(path);
        let mut found = self.tree.stat(&mut self.connection(), path).await?;
        // A list of Samba describes what a link leads to, and this answer the link itself.
        if found.is_link()
            && let Ok(there) = self.tree.resolve(&mut self.connection(), path).await
        {
            found = there.info;
        }
        if found.is_directory != folder {
            return Err(Error::Absent);
        }
        let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path);
        Ok(entry(name, folder, found.size, found.modified))
    }

    async fn stream(&self, file: &str, range: Range<u64>, mark: Option<&Mark>) -> Result<Pieces> {
        let reader = self.tree.open_file_reader(self.connection(), &self.path(file)).await?;
        let about = reader.info();
        if let Some(mark) = mark {
            Expect::Same(mark.clone()).check(Ok(entry("", false, about.size, about.modified)))?;
        }
        let end = range.end.min(reader.size());
        let starts = (range.start..end).step_by(PIECE as usize);
        let reader: Arc<FileReader> = Arc::new(reader);
        let pieces = stream::iter(starts).map(move |start| {
            let reader = reader.clone();
            async move {
                let wanted = (end - start).min(PIECE);
                let found = reader.read_at(start, wanted).await?;
                if found.len() as u64 == wanted { Ok(Bytes::from(found)) } else { Err(Error::Changed) }
            }
        });
        Ok(pieces.buffered(AT_ONCE).boxed())
    }

    async fn replace(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<Entry> {
        expect.check(self.look(file, false).await)?;
        let target = self.path(file);
        let new = self.path(&beside(file));
        let result = async {
            self.send(&new, &target, source, progress).await?;
            if !matches!(expect, Expect::Absent) {
                expect.check(self.look(file, false).await)?;
            }
            // Where nothing should be, the server itself refuses to replace anything.
            self.swap(&new, &target, !matches!(expect, Expect::Absent)).await
        };
        let result = result.await;
        if result.is_err() {
            let _ = self.tree.delete_file(&mut self.connection(), &new).await;
        }
        result?;
        let entry = self.look(file, false).await?;
        if entry.size != source.size() {
            return Err(Error::Unreachable("the file did not arrive completely".to_owned()));
        }
        Ok(entry)
    }

    async fn send(&self, new: &str, old: &str, source: &Source, progress: &Progress) -> Result<()> {
        let mut writer = self.tree.create_file_writer_exclusive(self.connection(), new).await?;
        let result = async {
            // Before the first byte, so that nobody can read a private file while it is on its way.
            let created = self.like(new, old).await?;
            for start in (0..source.size()).step_by(PIECE as usize) {
                let end = (start + PIECE).min(source.size());
                progress.turn((end - start) as usize, || {}).await;
                writer.write_chunk(&source.content()[start as usize..end as usize]).await?;
                progress.add(end - start);
            }
            Ok::<_, Error>(created)
        };
        let created = match result.await {
            Ok(created) => created,
            Err(error) => {
                let _ = writer.abort().await;
                return Err(error);
            }
        };
        if writer.finish().await? != source.size() {
            return Err(Error::Full);
        }
        // The time of a file is when a person changed it, and not when it arrived.
        let mut times = FileTimes::new();
        if let Some(created) = created.filter(|time| *time != FileTime::ZERO) {
            times = times.set_created(created);
        }
        if let Some(modified) = source.modified {
            times = times.set_modified(modified);
        }
        // Not every server allows this, and the content matters more.
        let _ = self.tree.set_times(&mut self.connection(), new, times).await;
        Ok(())
    }

    /// The new file gets the permissions and the small things of the old one. Answers when that one was made.
    async fn like(&self, new: &str, old: &str) -> Result<Option<FileTime>> {
        let connection = &mut self.connection();
        let about = match self.tree.stat(connection, old).await {
            Ok(about) => about,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        // Not every server has permissions, or shows them.
        if let Ok(before) = self.tree.get_security_descriptor(connection, old).await
            && let Some(rights) = before.dacl().filter(|rights| rights.has_explicit_entries() || rights.is_protected())
        {
            let _ = self.tree.set_dacl(connection, new, rights).await;
        }
        for found in self.tree.list_streams(connection, old).await.unwrap_or_default() {
            // The content itself has no name.
            if found.name.is_empty() || found.size > BESIDE {
                continue;
            }
            if let Ok(content) = self.tree.read_stream(connection, old, &found.name).await {
                let _ = self.tree.write_stream(connection, new, &found.name, &content).await;
            }
        }
        Ok(Some(about.created))
    }

    async fn swap(&self, new: &str, file: &str, replace: bool) -> Result<()> {
        let connection = &mut self.connection();
        let options = RenameOptions::new().replace_if_exists(replace);
        let Err(error) = self.tree.rename_with(connection, new, file, options).await else { return Ok(()) };
        let open = matches!(error.kind(), ErrorKind::AccessDenied | ErrorKind::SharingViolation);
        if !replace || !open || self.protected(file).await? || self.place_of(file).await? != Place::Here {
            return Err(error.into());
        }
        // No file can take the place of one that somebody is reading. But that one may leave its place, and whoever
        // reads it does not notice. Only a program that allows nobody else, such as Word, keeps it where it is.
        let old = self.aside(file).await?;
        if let Err(error) = self.tree.rename(connection, new, file).await {
            self.tree.rename(connection, &old, file).await?;
            return Err(error.into());
        }
        let _ = self.tree.delete_file(connection, &old).await;
        Ok(())
    }

    async fn aside(&self, file: &str) -> Result<String> {
        let old = beside(file).trim_start_matches('/').to_owned();
        self.tree.rename(&mut self.connection(), file, &old).await?;
        Ok(old)
    }

    /// Whether somebody has marked the file as read only.
    async fn protected(&self, file: &str) -> Result<bool> {
        let about = self.tree.stat(&mut self.connection(), file).await?;
        Ok(about.attributes.contains(FileAttributes::READONLY))
    }

    /// A file that somebody is reading keeps its name until they are done. So it gets another name first, and the old
    /// one is free at once.
    async fn delete(&self, file: &str) -> Result<()> {
        if self.place_of(file).await? == Place::Elsewhere {
            return Err(only_there());
        }
        let old = self.aside(file).await?;
        if let Err(error) = self.tree.delete_file(&mut self.connection(), &old).await {
            self.tree.rename(&mut self.connection(), &old, file).await?;
            return Err(error.into());
        }
        Ok(())
    }

    /// The numbers of a folder and of the one above it, without reading all of it. Servers name these two first.
    async fn numbers_of(&self, folder: &str) -> Result<(Option<u64>, Option<u64>)> {
        let first = self.first_of(folder).await?;
        Ok((number(&first, "."), number(&first, "..")))
    }

    async fn first_of(&self, folder: &str) -> Result<Vec<DirectoryEntry>> {
        let mut reader = self.tree.open_directory_reader_with(self.connection(), folder, numbered()).await?;
        let first = reader.next_batch().await?.unwrap_or_default();
        let _ = reader.close().await;
        Ok(first)
    }

    /// What no other folder has. The number alone is not enough, because every disk of a server begins with the same
    /// ones.
    async fn itself(&self, folder: &str) -> Result<Option<(u64, [FileTime; 3])>> {
        let first = self.first_of(folder).await?;
        let Some(here) = first.iter().find(|found| found.name == ".") else { return Ok(None) };
        Ok(number(&first, ".").map(|number| (number, [here.created, here.modified, here.changed])))
    }

    /// Whether the server says the truth about the way up. If it does not do so for a new folder, its numbers say
    /// nothing about links, and nobody could delete a folder any more.
    async fn knows_the_way_up(&self, around: &str, above: Option<u64>) -> bool {
        let path = join(around, &away());
        if self.tree.create_directory(&mut self.connection(), &path).await.is_err() {
            return true;
        }
        let found = self.numbers_of(&path).await;
        let _ = self.tree.delete_directory(&mut self.connection(), &path).await;
        // No answer is no reason to trust a folder.
        found.map_or(true, |(_, up)| up == above)
    }

    async fn is_link(&self, path: &str) -> Result<bool> {
        Ok(self.tree.stat(&mut self.connection(), path).await?.is_link())
    }

    /// What the server calls a file or folder by itself, with the way to it. Older servers do not say it.
    async fn real(&self, path: &str) -> Result<Option<String>> {
        if path.is_empty() {
            return Ok(Some(String::new()));
        }
        match self.tree.resolve(&mut self.connection(), path).await {
            Ok(found) => Ok(Some(found.path.trim_start_matches('/').to_owned())),
            Err(error) if error.kind() == ErrorKind::Unsupported => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    async fn around(&self, folder: &str, exact: bool) -> Result<Around> {
        let real = self.real(folder).await?;
        Ok(Around { folder: folder.to_owned(), real, exact, found: OnceCell::new(), same: HashMap::new().into() })
    }

    /// What is in this folder, with the numbers.
    async fn content<'a>(&self, around: &'a Around) -> Result<&'a [DirectoryEntry]> {
        let found = around.found.get_or_try_init(|| self.everything(&around.folder, numbered())).await?;
        Ok(found)
    }

    /// Whether this is another way to the same folder. Samba 4.19 says where a folder behind a link really is, but only
    /// for what is in it and not for the folder itself.
    async fn is_same(&self, around: &Around, real: &str) -> Result<bool> {
        if real == around.real.as_deref().unwrap_or(&around.folder) {
            return Ok(true);
        }
        if around.exact {
            return Ok(false);
        }
        let known = || around.same.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(same) = known().get(real) {
            return Ok(*same);
        }
        let mut same = false;
        // Somebody can put something into the folder between the two looks.
        for _ in 0..3 {
            let (here, there) = match future::join(self.itself(&around.folder), self.itself(real)).await {
                (Err(error @ Error::Unreachable(_)), _) | (_, Err(error @ Error::Unreachable(_))) => return Err(error),
                (here, there) => (here.ok().flatten(), there.ok().flatten()),
            };
            same = here.is_some() && here == there;
            if same || here.map(|here| here.0) != there.map(|there| there.0) {
                break;
            }
        }
        known().insert(real.to_owned(), same);
        Ok(same)
    }

    /// Whether the server means this file or folder itself. Samba 4.20 and 4.21 show a link as what it leads to, and
    /// would rename and delete that.
    async fn place(&self, around: &Around, name: &str) -> Result<Place> {
        let path = join(&around.folder, name);
        let found = match self.real(&path).await {
            Ok(Some(found)) => {
                let (above, other) = found.rsplit_once('/').unwrap_or(("", &found));
                if self.is_same(around, above).await?
                    && (other == name || is_its_name(self.content(around).await?, name, other))
                {
                    return Ok(Place::Here);
                }
                Ok(Place::Elsewhere)
            }
            // Without an answer, or if it has gone in the meantime, the server can still know that it is a link.
            Ok(None) | Err(Error::Absent) => Ok(Place::Here),
            Err(error @ Error::Unreachable(_)) => return Err(error),
            Err(error) => Err(error),
        };
        match self.is_link(&path).await {
            // It renames and deletes only the link.
            Ok(true) => Ok(Place::Link),
            Ok(false) | Err(Error::Absent) => found,
            Err(error) => Err(error),
        }
    }

    async fn place_of(&self, path: &str) -> Result<Place> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        self.place(&self.around(folder, false).await?, name).await
    }

    /// Where the way through a folder begins. Nothing if it is a link, and an error if the server does not know that.
    async fn way_to(&self, folder: &str) -> Result<Option<Way>> {
        let (above, name) = folder.rsplit_once('/').unwrap_or(("", folder));
        let around = &self.around(above, false).await?;
        let found = self.content(around).await?;
        match self.place(around, name).await? {
            Place::Here => {}
            Place::Link => return Ok(None),
            Place::Elsewhere => return Err(only_there()),
        }
        for other in twins(found, name) {
            if self.place(around, other).await? == Place::Here {
                return Err(two_names());
            }
        }
        let (here, up) = self.numbers_of(folder).await?;
        let top = match self.numbers_of("").await {
            Ok((top, _)) => top,
            Err(error @ Error::Unreachable(_)) => return Err(error),
            // Many people may only look into their own folder of a share.
            Err(_) => None,
        };
        let mut way = Way { top, above: number(found, ".") };
        if way.leads_away(here, up) && !self.knows_the_way_up(above, way.above).await {
            way.above = None;
        }
        if way.leads_away(here, up) {
            return if self.is_link(folder).await? { Ok(None) } else { Err(only_there()) };
        }
        Ok(Some(way))
    }

    /// What is in a folder. Nothing if it is a link, and an error if the server does not know that.
    async fn inside(&self, folder: &str, way: Way) -> Result<Option<Inside>> {
        let around = &self.around(folder, true).await?;
        let found = self.content(around).await?;
        let here = number(found, ".");
        // Most versions of Samba show a link as the folder that it leads to. But from there, the way up is another one.
        if way.leads_away(here, number(found, "..")) {
            return if self.is_link(folder).await? { Ok(None) } else { Err(only_there()) };
        }
        let mut inside = Inside { here, way: way.below(here), ..Inside::default() };
        let all: Vec<_> = found.iter().filter(|entry| is_inside(entry)).collect();
        for some in all.chunks(AT_ONCE) {
            let asks: Vec<_> = some.iter().map(|entry| self.place(around, &entry.name)).collect();
            for (entry, place) in some.iter().zip(future::join_all(asks).await) {
                let path = join(folder, &entry.name);
                match place? {
                    Place::Elsewhere => return Err(only_there()),
                    Place::Link => inside.links.push(path),
                    Place::Here if entry.is_link() => inside.links.push(path),
                    Place::Here if entry.is_directory => inside.folders.push(path),
                    Place::Here => inside.files.push(path),
                }
            }
        }
        Ok(Some(inside))
    }

    async fn delete_folder(&self, folder: String) -> Result<()> {
        let Some(way) = self.way_to(&folder).await? else {
            return Ok(self.tree.delete_link(&mut self.connection(), &folder).await?);
        };
        self.look_through(&folder, way).await?;
        self.delete_all(folder, way).await
    }

    /// Goes through everything before anything is deleted, so that nobody ends with half a folder.
    async fn look_through(&self, folder: &str, way: Way) -> Result<()> {
        let (mut count, mut seen) = (0, HashSet::new());
        let mut waiting = vec![(folder.to_owned(), way)];
        while let Some((folder, way)) = waiting.pop() {
            let inside = match self.inside(&folder, way).await {
                Ok(Some(inside)) => inside,
                Ok(None) | Err(Error::Absent) => continue,
                Err(error) => return Err(error),
            };
            count += 1;
            if count > MOST {
                return Err(too_many());
            }
            if inside.here.is_some_and(|here| !seen.insert(here)) {
                return Err(two_names());
            }
            waiting.extend(inside.folders.into_iter().map(|folder| (folder, inside.way)));
        }
        Ok(())
    }

    /// Without calling itself: a folder can be deeper than the memory of a small device allows.
    async fn delete_all(&self, folder: String, way: Way) -> Result<()> {
        let connection = &mut self.connection();
        let mut waiting = vec![(folder, way, false)];
        while let Some((folder, way, empty)) = waiting.pop() {
            if empty {
                let answer =
                    self.tree.delete_directory(connection, &folder).await.map_err(|error| match error.status() {
                        // A link that leads nowhere, for example.
                        Some(NtStatus::DIRECTORY_NOT_EMPTY) => {
                            Error::Refused("something is in this folder that the server does not show".to_owned())
                        }
                        _ => error.into(),
                    });
                gone(answer, waiting.is_empty())?;
                continue;
            }
            // Somebody can have changed something since the first look.
            let inside = match self.inside(&folder, way).await {
                Ok(Some(inside)) => inside,
                Ok(None) => {
                    let answer = self.tree.delete_link(connection, &folder).await;
                    gone(answer.map_err(Error::from), waiting.is_empty())?;
                    continue;
                }
                Err(Error::Absent) if !waiting.is_empty() => continue,
                Err(error) => return Err(error),
            };
            waiting.push((folder, way, true));
            waiting.extend(inside.folders.into_iter().map(|folder| (folder, inside.way, false)));
            for link in &inside.links {
                gone(self.tree.delete_link(connection, link).await.map_err(Error::from), false)?;
            }
            let files: Vec<_> = inside.files.iter().map(String::as_str).collect();
            for answer in self.tree.delete_files(connection, &files).await {
                gone(answer.map_err(Error::from), false)?;
            }
        }
        Ok(())
    }
}

/// Somebody else was faster, and perhaps somebody is still reading it. That only matters for the folder as a whole.
fn gone(answer: Result<()>, whole: bool) -> Result<()> {
    if answer == Err(Error::Absent) && !whole { Ok(()) } else { answer }
}

/// A folder, and what somebody has to know about it to say where the things in it are.
struct Around {
    folder: String,
    /// What the server calls it, with the way to it.
    real: Option<String>,
    /// Only this way counts. Everything in here is about to be deleted, so the folder itself must not be a link.
    exact: bool,
    found: OnceCell<Vec<DirectoryEntry>>,
    /// Other ways, and whether they lead to this folder.
    same: std::sync::Mutex<HashMap<String, bool>>,
}

/// What a server means with a name.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Here,
    /// A link, and the server knows it.
    Link,
    /// A link that the server takes for what it leads to.
    Elsewhere,
}

#[derive(Default)]
struct Inside {
    here: Option<u64>,
    /// For the folders in it.
    way: Way,
    links: Vec<String>,
    folders: Vec<String>,
    files: Vec<String>,
}

/// The numbers of the share itself and of the folder above, if the server has such numbers.
#[derive(Clone, Copy, Default)]
struct Way {
    top: Option<u64>,
    above: Option<u64>,
}

impl Way {
    /// For what is in the folder with this number.
    fn below(self, here: Option<u64>) -> Self {
        Self { above: self.above.and(here), ..self }
    }

    /// Whether a folder with this number, and this one above it, is somewhere else than its name says. The share itself
    /// is in no folder, and servers do not say what is above it.
    fn leads_away(self, here: Option<u64>, up: Option<u64>) -> bool {
        let same = |other: Option<u64>| here.is_some() && here == other;
        same(self.top) || same(self.above) || (self.above.is_some() && up != self.above)
    }
}

fn numbered() -> ListOptions {
    ListOptions::new().index_numbers(true)
}

fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.to_owned() } else { format!("{folder}/{name}") }
}

fn only_there() -> Error {
    Error::Refused("a link can only be changed on the server".to_owned())
}

/// The server takes both for the folder, so nobody can say which one is the link.
fn two_names() -> Error {
    Error::Refused("this folder has two names, and one of them is a link".to_owned())
}

/// Whether a file that is called `name` in this folder can have `other` as its real name. Samba shows names that Windows
/// does not allow in another way. But a link to something beside it has another real name as well.
fn is_its_name(around: &[DirectoryEntry], name: &str, other: &str) -> bool {
    let around: Vec<_> = around.iter().map(|entry| (entry.name.as_str(), entry.index_number)).collect();
    can_be_called(&around, name, other)
}

fn can_be_called(around: &[(&str, Option<u64>)], name: &str, other: &str) -> bool {
    let Some((_, own)) = around.iter().find(|(found, _)| *found == name) else {
        return name.to_lowercase() == other.to_lowercase();
    };
    own.is_some() && !around.iter().any(|(found, number)| *found == other || (*found != name && number == own))
}

/// Servers also name the folder itself and the one above it.
fn is_inside(found: &DirectoryEntry) -> bool {
    !["", ".", ".."].contains(&found.name.as_str()) && !found.name.contains('/')
}

/// What the server calls a folder by itself, whatever name leads to it. Not every server says it, and a disk of Windows
/// without such numbers says the highest one.
fn number(found: &[DirectoryEntry], name: &str) -> Option<u64> {
    let lower = name.to_lowercase();
    let same = found.iter().find(|found| found.name == name);
    let same = same.or_else(|| found.iter().find(|found| found.name.to_lowercase() == lower));
    same?.index_number.filter(|number| *number != u64::MAX)
}

/// Other names next to this one that lead to the same folder.
fn twins<'a>(around: &'a [DirectoryEntry], name: &str) -> Vec<&'a str> {
    let Some(number) = number(around, name) else { return Vec::new() };
    let same =
        around.iter().filter(|found| is_inside(found) && found.is_directory && found.index_number == Some(number));
    let mut names: Vec<_> = same.map(|found| found.name.as_str()).collect();
    let own = names.iter().position(|found| *found == name);
    let own = own.or_else(|| names.iter().position(|found| found.to_lowercase() == name.to_lowercase()));
    own.map(|own| names.remove(own));
    names
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::Provider;

    #[test]
    fn a_folder_behind_a_link_has_another_way_up() {
        let way = Way { top: Some(1), above: Some(5) };
        assert!(!way.leads_away(Some(7), Some(5)));
        assert!(way.leads_away(Some(7), Some(6)), "a folder somewhere else");
        assert!(way.leads_away(Some(1), None) && way.leads_away(Some(1), Some(5)), "the share itself");
        assert!(way.leads_away(Some(5), Some(4)) && way.leads_away(Some(5), Some(5)), "the folder above");
        // Whoever may not look at the top of the share has no number for it.
        assert!(Way { top: None, ..way }.leads_away(Some(1), None));
        // A server without such numbers, or with wrong ones.
        let without = Way { above: None, ..way };
        assert!(!without.leads_away(None, None) && !without.leads_away(Some(7), Some(7)));
        assert!(without.leads_away(Some(1), Some(1)));
        assert!(!Way::default().below(Some(7)).leads_away(Some(8), Some(9)));
    }

    #[test]
    fn a_short_name_is_no_link() {
        let around = [("REALL~XY.TXT", Some(7)), ("Plan.txt", Some(8)), ("plan.txt", Some(9))];
        assert!(can_be_called(&around, "REALL~XY.TXT", "Really?.txt"));
        assert!(!can_be_called(&around, "REALL~XY.TXT", "Plan.txt"), "a link to another file");
        assert!(!can_be_called(&around, "plan.txt", "Plan.txt"), "only one of two names is a link");
        assert!(can_be_called(&around, "PLAN.txt", "Plan.txt"), "written in another way than on the server");
        // The link and the file with the short name are the same for the server.
        let around = [("REALL~XY.TXT", Some(7)), ("Link.txt", Some(7))];
        assert!(!can_be_called(&around, "Link.txt", "Really?.txt"));
        assert!(!can_be_called(&[("Link.txt", None)], "Link.txt", "Really?.txt"), "nobody knows");
    }

    #[test]
    fn people_write_the_same_place_in_many_ways() {
        let place = |share: &str, folder: &str, user: &str| {
            let options = [("host", "nas.local"), ("share", share), ("folder", folder), ("user", user)];
            let smb = Smb::new(&Target::new(Provider::Smb, &options), &Secrets::default()).unwrap();
            let Smb { config, share, folder, .. } = smb;
            (config.addr, share, folder, config.domain, config.username)
        };
        let wanted = |folder: &str, domain: &str| {
            ("nas.local:445".to_owned(), "photos".to_owned(), folder.to_owned(), domain.to_owned(), "anna".to_owned())
        };
        assert_eq!(place("photos", "", "anna"), wanted("", ""));
        assert_eq!(place("/photos/", "/holidays/2026/", "anna"), wanted("holidays/2026", ""));
        assert_eq!(place(r"photos\holidays", "2026", r"OFFICE\anna"), wanted("holidays/2026", "OFFICE"));
        let without = Target::new(Provider::Smb, &[("share", "photos")]);
        assert!(matches!(Smb::new(&without, &Secrets::default()), Err(Error::Address(_))));
    }
}
