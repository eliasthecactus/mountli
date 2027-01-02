//! Shared folders of a NAS, of Windows and of Samba.

use std::{collections::HashMap, ops::Range, sync::Arc};

use bytes::Bytes;
use futures_util::{
    FutureExt, StreamExt,
    future::{self, BoxFuture, Either},
    stream,
};
use smb2::{
    ClientConfig, DirectoryEntry, ErrorKind, FileTimes, RenameOptions, SmbClient, Tree,
    client::{Connection, FileNotifyEvent, ListOptions, Watcher, stream::FileReader},
    pack::FileTime,
    types::{flags::FileAttributes, status::NtStatus},
};
use tokio::sync::Mutex;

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

    pub async fn rename(&self, from: &str, to: &str, _: bool) -> Result<()> {
        let share = self.share().await?;
        // The server itself refuses a name that is taken.
        let answer = share.tree.rename(&mut share.connection(), &share.path(from), &share.path(to)).await;
        self.after(&share, answer.map_err(Error::from)).await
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
        found.retain(inside);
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
        // Windows marks its own things this way, such as the recycle bin of a disk, and no program shows them.
        let own = |bits: FileAttributes| bits.contains(FileAttributes::HIDDEN) && bits.contains(FileAttributes::SYSTEM);
        Ok(found
            .into_iter()
            .filter(|found| !own(found.attributes) && !(found.is_link() && !found.is_directory))
            .map(|found| entry(&found.name, found.is_directory, found.size, found.modified))
            .collect())
    }

    async fn look(&self, path: &str, folder: bool) -> Result<Entry> {
        let found = self.tree.stat(&mut self.connection(), &self.path(path)).await?;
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
        if !replace || !open || self.protected(file).await? {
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
        if self.is_elsewhere(file).await? {
            return Err(only_there());
        }
        let old = self.aside(file).await?;
        if let Err(error) = self.tree.delete_file(&mut self.connection(), &old).await {
            self.tree.rename(&mut self.connection(), &old, file).await?;
            return Err(error.into());
        }
        Ok(())
    }

    /// The number of a folder, without reading all of it. Servers name the folder itself first.
    async fn number_of(&self, folder: &str) -> Result<Option<u64>> {
        let options = ListOptions::new().index_numbers(true);
        let mut reader = self.tree.open_directory_reader_with(self.connection(), folder, options).await?;
        let first = reader.next_batch().await?.unwrap_or_default();
        let _ = reader.close().await;
        Ok(number(&first, "."))
    }

    /// Whether the server says the truth about the way up. If it does not do so for a new folder, its numbers say
    /// nothing about links, and nobody could delete a folder any more.
    async fn knows_the_way_up(&self, around: &str, above: Option<u64>) -> bool {
        let path = format!("{around}/{}", away()).trim_start_matches('/').to_owned();
        if self.tree.create_directory(&mut self.connection(), &path).await.is_err() {
            return true;
        }
        let found = self.everything(&path, ListOptions::new().index_numbers(true)).await;
        let _ = self.tree.delete_directory(&mut self.connection(), &path).await;
        found.is_ok_and(|found| number(&found, "..") == above)
    }

    async fn is_link(&self, path: &str) -> Result<bool> {
        Ok(self.tree.stat(&mut self.connection(), path).await?.is_link())
    }

    /// Whether the server takes another file for this one. Samba 4.20 and 4.21 do so with a link to a file: they show it
    /// as a file of its own, and would delete the one behind it.
    async fn is_elsewhere(&self, file: &str) -> Result<bool> {
        let found = match self.tree.resolve(&mut self.connection(), file).await.map_err(Error::from) {
            Ok(found) => found.path,
            Err(error @ Error::Unreachable(_)) => return Err(error),
            // An older server does not say it, or the file has gone in the meantime.
            Err(_) => return Ok(false),
        };
        let same = |one: &str, other: &str| one.to_lowercase() == other.to_lowercase();
        let found = found.trim_start_matches('/');
        if same(found, file) {
            return Ok(false);
        }
        let apart = |path: &str| {
            path.rsplit_once('/').map_or((String::new(), path.to_owned()), |(a, b)| (a.to_owned(), b.to_owned()))
        };
        let ((above, name), (real, other)) = (apart(file), apart(found));
        // The whole folder can have been opened through a link, and then the file is where it should be.
        let here = self.number_of(&above).await?;
        let elsewhere = !same(&name, &other) || here.is_none() || here != self.number_of(&real).await?;
        // A server that knows its links only deletes the link.
        Ok(elsewhere && !self.is_link(file).await?)
    }

    async fn all_are_here(&self, files: &[String]) -> Result<()> {
        for some in files.chunks(AT_ONCE) {
            let asks: Vec<_> = some.iter().map(|file| self.is_elsewhere(file)).collect();
            if future::try_join_all(asks).await?.contains(&true) {
                return Err(only_there());
            }
        }
        Ok(())
    }

    /// What is in a folder that is really there, and its number. If it is a link, only the sign goes, and never what it
    /// points to.
    async fn inside(&self, path: &str, way: Way) -> Result<Option<(Vec<DirectoryEntry>, Option<u64>)>> {
        let found = self.everything(path, ListOptions::new().index_numbers(true)).await?;
        let here = number(&found, ".");
        // Most versions of Samba show a link as the folder that it leads to. But from there, the way up is another one.
        if way.leads_away(here, number(&found, "..")) || (here.is_none() && self.is_link(path).await?) {
            self.delete_link(path).await?;
            return Ok(None);
        }
        Ok(Some((found.into_iter().filter(inside).collect(), here)))
    }

    /// Some servers do not know that this is a link. They would delete what it leads to.
    async fn delete_link(&self, path: &str) -> Result<()> {
        if !self.is_link(path).await? {
            return Err(only_there());
        }
        Ok(self.tree.delete_link(&mut self.connection(), path).await?)
    }

    async fn delete_folder(&self, folder: String) -> Result<()> {
        if self.is_link(&folder).await? {
            return self.delete_link(&folder).await;
        }
        let (around, name) = folder.rsplit_once('/').unwrap_or(("", &folder));
        let found = self.everything(around, ListOptions::new().index_numbers(true)).await?;
        for other in twins(&found, name) {
            if !self.is_link(format!("{around}/{other}").trim_start_matches('/')).await? {
                return Err(Error::Refused("this folder has two names, and one of them is a link".to_owned()));
            }
        }
        let mut way = Way { top: self.number_of("").await?, above: number(&found, ".") };
        let start = self.everything(&folder, ListOptions::new().index_numbers(true)).await?;
        if way.leads_away(number(&start, "."), number(&start, "..")) && !self.knows_the_way_up(around, way.above).await
        {
            way = Way::default();
        }
        self.look_for_links(&folder, way).await?;
        self.delete_all(folder, way).await
    }

    /// Goes through everything before anything is deleted, so that nobody ends with half a folder.
    async fn look_for_links(&self, folder: &str, way: Way) -> Result<()> {
        let mut seen = HashMap::new();
        let mut waiting = vec![(folder.to_owned(), way)];
        while let Some((folder, way)) = waiting.pop() {
            let (found, here) = match self.inside(&folder, way).await {
                Ok(Some(found)) => found,
                Ok(None) | Err(Error::Absent) => continue,
                Err(error) => return Err(error),
            };
            if seen.len() > MOST {
                return Err(too_many());
            }
            // Two names for the same folder. The one that is a link goes.
            if let Some(other) = way.below(here).above.and_then(|here| seen.insert(here, folder.clone())) {
                let link = if self.is_link(&folder).await? { &folder } else { &other };
                self.delete_link(link).await?;
                continue;
            }
            let mut files = Vec::new();
            for found in found {
                let path = format!("{folder}/{}", found.name);
                if found.is_link() {
                    self.delete_link(&path).await?;
                } else if found.is_directory {
                    waiting.push((path, way.below(here)));
                } else {
                    files.push(path);
                }
            }
            self.all_are_here(&files).await?;
        }
        Ok(())
    }

    /// Without calling itself: a folder can be deeper than the memory of a small device allows.
    async fn delete_all(&self, folder: String, way: Way) -> Result<()> {
        let connection = &mut self.connection();
        let mut waiting = vec![(folder, way, false)];
        while let Some((folder, way, empty)) = waiting.pop() {
            if empty {
                self.tree.delete_directory(connection, &folder).await.map_err(|error| match error.status() {
                    // A link that leads nowhere, for example.
                    Some(NtStatus::DIRECTORY_NOT_EMPTY) => {
                        Error::Refused("something is in this folder that the server does not show".to_owned())
                    }
                    _ => error.into(),
                })?;
                continue;
            }
            // Somebody can have changed something since the first look.
            let (found, here) = match self.inside(&folder, way).await {
                Ok(Some(found)) => found,
                Ok(None) => continue,
                Err(Error::Absent) if !waiting.is_empty() => continue,
                Err(error) => return Err(error),
            };
            waiting.push((folder.clone(), way, true));
            let mut files = Vec::new();
            for found in found {
                let path = format!("{folder}/{}", found.name);
                if found.is_link() {
                    self.delete_link(&path).await?;
                } else if found.is_directory {
                    waiting.push((path, way.below(here), false));
                } else {
                    files.push(path);
                }
            }
            self.all_are_here(&files).await?;
            let files: Vec<_> = files.iter().map(String::as_str).collect();
            for answer in self.tree.delete_files(connection, &files).await {
                match answer.map_err(Error::from) {
                    // Somebody else was faster, and perhaps somebody is still reading it.
                    Ok(()) | Err(Error::Absent) => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(())
    }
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
        Self { above: self.top.and(here), ..self }
    }

    /// Whether a folder with this number, and this one above it, is somewhere else than its name says. The share itself
    /// is in no folder, and servers do not say what is above it.
    fn leads_away(self, here: Option<u64>, up: Option<u64>) -> bool {
        (here.is_some() && here == self.top) || self.above.zip(up).is_some_and(|(above, up)| above != up)
    }
}

fn only_there() -> Error {
    Error::Refused("a link can only be deleted on the server".to_owned())
}

/// Servers also name the folder itself and the one above it.
fn inside(found: &DirectoryEntry) -> bool {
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
    let same = around.iter().filter(|found| inside(found) && found.is_directory && found.index_number == Some(number));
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
