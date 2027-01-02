//! Old servers, with or without encryption.

use std::{
    ops::Range,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use bytes::{Bytes, BytesMut};
use futures_util::{StreamExt, stream};
#[cfg(not(target_os = "android"))]
use rustls_platform_verifier::BuilderVerifierExt;
use suppaftp::{
    FtpError, Mode, Status,
    list::ListParser,
    tokio::{AsyncRustlsConnector, AsyncRustlsFtpStream, AsyncRustlsStream, TransferStream},
    types::{Features, FileType},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{OwnedSemaphorePermit, Semaphore},
    time::timeout,
};
use tokio_rustls::{TlsConnector, rustls::ClientConfig};

use crate::{
    Entry, Error, Expect, MOST, Mark, PATIENCE, Pieces, Progress, Result, Secrets, Source, Target, beside, too_many,
};

const PIECE: usize = 64 * 1024;
/// Every link in a list costs two more questions, and a folder can have thousands.
const LINKS: usize = 1_000;
/// Every transfer needs a connection of its own, and many servers allow only a few.
const CONNECTIONS: usize = 4;
/// A server ends a connection that is not used, often after a minute or more.
const STALE: Duration = Duration::from_secs(45);

pub struct Ftp {
    host: String,
    port: u16,
    user: String,
    password: String,
    folder: String,
    encryption: Encryption,
    tls: Arc<ClientConfig>,
    free: Arc<Mutex<Vec<(SystemTime, Connection)>>>,
    limit: Arc<Semaphore>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Encryption {
    /// Asks for encryption on the usual port. The normal case.
    Asked,
    /// Encrypted from the first byte, on port 990.
    Always,
    None,
}

struct Connection {
    stream: AsyncRustlsFtpStream,
    features: Features,
}

/// A connection for one question or one transfer. It goes back only if everything went well.
struct Borrowed {
    connection: Connection,
    free: Arc<Mutex<Vec<(SystemTime, Connection)>>>,
    _permit: OwnedSemaphorePermit,
}

impl Borrowed {
    fn give_back(self) {
        self.free.lock().unwrap_or_else(PoisonError::into_inner).push((SystemTime::now(), self.connection));
    }
}

impl std::fmt::Debug for Ftp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ftp")
    }
}

impl From<FtpError> for Error {
    fn from(error: FtpError) -> Self {
        let FtpError::UnexpectedResponse(response) = &error else { return Self::Unreachable(error.to_string()) };
        let text = String::from_utf8_lossy(&response.body).trim().to_owned();
        match response.status {
            Status::NotLoggedIn => Self::Login,
            Status::ExceededStorage => Self::Full,
            // Stands for "it is not there" and for "you may not". See `Connection::sure`.
            Status::FileUnavailable
            | Status::BadFilename
            | Status::CommandNotImplemented
            | Status::NotImplementedParameter => Self::Refused(text),
            _ => Self::Unreachable(text),
        }
    }
}

/// No single step may take longer than this. Whole transfers have no limit.
async fn soon<T, E: Into<Error>>(step: impl Future<Output = std::result::Result<T, E>>) -> Result<T> {
    match timeout(PATIENCE, step).await {
        Ok(answer) => answer.map_err(Into::into),
        Err(_) => Err(Error::Unreachable("no answer".to_owned())),
    }
}

impl Ftp {
    pub fn new(target: &Target, secrets: &Secrets) -> Result<Self> {
        let encryption = match target.get("encryption") {
            "" | "asked" => Encryption::Asked,
            "always" => Encryption::Always,
            "none" => Encryption::None,
            _ => return Err(Error::Address("\"encryption\" is asked, always or none".to_owned())),
        };
        let (host, port) = target.host(if encryption == Encryption::Always { 990 } else { 21 })?;
        let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
        let tls = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|error| Error::Here(error.to_string()))?;
        #[cfg(not(target_os = "android"))]
        let tls = tls.with_platform_verifier().map_err(|error| Error::Here(error.to_string()))?;
        #[cfg(target_os = "android")]
        let tls = {
            let mut trusted = tokio_rustls::rustls::RootCertStore::empty();
            trusted.add_parsable_certificates(crate::certificates::TRUSTED.iter().cloned());
            tls.with_root_certificates(trusted)
        };
        let tls = tls.with_no_client_auth();
        let (user, password) = match target.get("user") {
            "" => ("anonymous", "anonymous"),
            user => (user, secrets.get("password")),
        };
        Ok(Self {
            host,
            port,
            user: user.to_owned(),
            password: password.to_owned(),
            folder: target.folder().trim_end_matches('/').to_owned(),
            encryption,
            tls: Arc::new(tls),
            free: Arc::default(),
            limit: Arc::new(Semaphore::new(CONNECTIONS)),
        })
    }

    async fn borrow(&self) -> Result<Borrowed> {
        let permit = self.limit.clone().acquire_owned().await.map_err(|error| Error::Here(error.to_string()))?;
        loop {
            let found = self.free.lock().unwrap_or_else(PoisonError::into_inner).pop();
            let Some((since, mut connection)) = found else { break };
            let fresh = since.elapsed().is_ok_and(|age| age < STALE);
            if fresh || soon(connection.stream.noop()).await.is_ok() {
                return Ok(Borrowed { connection, free: self.free.clone(), _permit: permit });
            }
        }
        let connection = soon(self.connect()).await?;
        Ok(Borrowed { connection, free: self.free.clone(), _permit: permit })
    }

    async fn connect(&self) -> Result<Connection> {
        let address = (self.host.as_str(), self.port);
        // One configuration for all connections: many servers want the data connection to continue the same session.
        let connector = || AsyncRustlsConnector::from(TlsConnector::from(self.tls.clone()));
        let mut stream = match self.encryption {
            Encryption::None => AsyncRustlsFtpStream::connect(address).await?,
            Encryption::Asked => {
                AsyncRustlsFtpStream::connect(address).await?.into_secure(connector(), &self.host).await?
            }
            Encryption::Always => {
                AsyncRustlsFtpStream::connect_secure_implicit(address, connector(), &self.host).await?
            }
        };
        stream.login(&self.user, &self.password).await?;
        stream.set_mode(Mode::ExtendedPassive);
        stream.transfer_type(FileType::Binary).await?;
        let features = stream.feat().await.unwrap_or_default();
        // Behind a router, servers often name an address that only exists on their side.
        stream.set_passive_nat_workaround(true);
        Ok(Connection { stream, features })
    }

    fn path(&self, path: &str) -> String {
        match format!("{}/{}", self.folder, path.trim_matches('/')) {
            path if path.len() > 1 => path.trim_end_matches('/').to_owned(),
            path => path,
        }
    }

    pub async fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        let mut borrowed = self.borrow().await?;
        let entries = borrowed.connection.list(&self.path(folder)).await?;
        borrowed.give_back();
        Ok(entries)
    }

    pub async fn look(&self, path: &str, folder: bool) -> Result<Entry> {
        let mut borrowed = self.borrow().await?;
        let entry = borrowed.connection.look(&self.path(path), folder).await;
        if !matches!(entry, Err(Error::Unreachable(_))) {
            borrowed.give_back();
        }
        entry
    }

    pub async fn stream(&self, file: &str, range: Range<u64>, mark: Option<&Mark>) -> Result<Pieces> {
        let mut borrowed = self.borrow().await?;
        let path = self.path(file);
        if let Some(mark) = mark {
            let entry = borrowed.connection.look(&path, false).await?;
            let size = entry.size;
            Expect::Same(mark.clone()).check(Ok(entry))?;
            if size < range.end {
                return Err(Error::Changed);
            }
        }
        soon(borrowed.connection.stream.resume_transfer(range.start as usize)).await?;
        let transfer = soon(borrowed.connection.stream.retr_as_stream(&path)).await?;
        let start = (range.end - range.start, transfer, borrowed);
        let pieces = stream::unfold(Some(start), |state| async {
            let (missing, mut transfer, borrowed) = state?;
            if missing == 0 {
                end(transfer, borrowed).await;
                return None;
            }
            let mut piece = BytesMut::with_capacity(PIECE);
            // Small pieces that arrive together go on together.
            while piece.len() < PIECE && (piece.len() as u64) < missing {
                match timeout(PATIENCE, transfer.read_buf(&mut piece)).await {
                    Ok(Ok(0)) => break,
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) => return Some((Err(Error::Unreachable(error.to_string())), None)),
                    Err(_) => return Some((Err(Error::Unreachable("no answer".to_owned())), None)),
                }
            }
            if piece.is_empty() {
                return Some((Err(Error::Unreachable("the transfer ended early".to_owned())), None));
            }
            piece.truncate(missing.min(piece.len() as u64) as usize);
            let missing = missing - piece.len() as u64;
            Some((Ok(piece.freeze()), Some((missing, transfer, borrowed))))
        });
        Ok(pieces.boxed())
    }

    pub async fn replace(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<Entry> {
        let path = self.path(file);
        let mut borrowed = self.borrow().await?;
        let connection = &mut borrowed.connection;
        expect.check(connection.look(&path, false).await)?;
        let new = beside(&path);
        let result = async {
            connection.send(&new, source, progress).await?;
            if connection.look(&new, false).await?.size != source.size() {
                return Err(Error::Unreachable("the file did not arrive completely".to_owned()));
            }
            expect.check(connection.look(&path, false).await)?;
            connection.swap(&new, &path, matches!(expect, Expect::Same(_))).await?;
            connection.look(&path, false).await
        };
        let result = result.await;
        if result.is_err() {
            let _ = soon(connection.stream.rm(&new)).await;
        }
        if !matches!(result, Err(Error::Unreachable(_))) {
            borrowed.give_back();
        }
        result
    }

    pub async fn rename(&self, from: &str, to: &str, folder: bool) -> Result<()> {
        let mut borrowed = self.borrow().await?;
        let (from, to) = (self.path(from), self.path(to));
        match borrowed.connection.look(&to, folder).await {
            Err(Error::Absent) => {}
            Ok(_) => return Err(Error::Exists),
            Err(error) => return Err(error),
        }
        soon(borrowed.connection.stream.rename(from, to)).await?;
        borrowed.give_back();
        Ok(())
    }

    pub async fn delete_file(&self, file: &str, mark: Option<&Mark>) -> Result<()> {
        let mut borrowed = self.borrow().await?;
        let path = self.path(file);
        if let Some(mark) = mark {
            Expect::Same(mark.clone()).check(borrowed.connection.look(&path, false).await)?;
        }
        soon(borrowed.connection.stream.rm(path)).await?;
        borrowed.give_back();
        Ok(())
    }

    pub async fn delete_folder(&self, folder: &str) -> Result<()> {
        let mut borrowed = self.borrow().await?;
        let mut waiting = vec![(self.path(folder), false)];
        while let Some((folder, empty)) = waiting.pop() {
            if empty {
                soon(borrowed.connection.stream.rmdir(folder)).await?;
                continue;
            }
            // Some servers show a link as the folder that it leads to. As a file, only the link goes, and on Windows as
            // an empty folder. Every real folder refuses the first, and the second as long as something is in it.
            let gone = match soon(borrowed.connection.stream.rm(&folder)).await {
                Err(Error::Unreachable(why)) => return Err(Error::Unreachable(why)),
                Err(_) => soon(borrowed.connection.stream.rmdir(&folder)).await,
                gone => gone,
            };
            match gone {
                Ok(()) => continue,
                Err(error @ Error::Unreachable(_)) => return Err(error),
                Err(_) => {}
            }
            waiting.push((folder.clone(), true));
            for entry in borrowed.connection.list(&folder).await? {
                let path = format!("{folder}/{}", entry.name);
                if entry.folder {
                    waiting.push((path, false));
                } else {
                    soon(borrowed.connection.stream.rm(path)).await?;
                }
            }
        }
        borrowed.give_back();
        Ok(())
    }

    pub async fn create_folder(&self, folder: &str) -> Result<()> {
        let mut borrowed = self.borrow().await?;
        let path = self.path(folder);
        if let Err(error) = soon(borrowed.connection.stream.mkdir(&path)).await {
            borrowed.connection.look(&path, true).await.map_err(|_| error)?;
        }
        borrowed.give_back();
        Ok(())
    }
}

/// Ends a transfer. If the file goes on, the server has to hear that nobody listens any more, and some take that badly.
async fn end(mut transfer: TransferStream<AsyncRustlsStream>, mut borrowed: Borrowed) {
    let mut more = [0; 1];
    let finished = match timeout(Duration::from_millis(200), transfer.read(&mut more)).await {
        Ok(Ok(0)) => soon(transfer.finish()).await,
        _ => soon(borrowed.connection.stream.abort(transfer)).await,
    };
    if finished.is_ok() && soon(borrowed.connection.stream.noop()).await.is_ok() {
        borrowed.give_back();
    }
}

impl Connection {
    fn can(&self, feature: &str) -> bool {
        self.features.keys().any(|name| name.eq_ignore_ascii_case(feature))
    }

    /// MLST stands for both of the newer commands, MLSD and MLST.
    fn exact(&self) -> bool {
        self.can("MLST")
    }

    async fn list(&mut self, folder: &str) -> Result<Vec<Entry>> {
        match self.list_once(folder, true).await {
            Err(error) => self.sure(folder, true, error).await.map(|_| Vec::new()),
            entries => entries,
        }
    }

    async fn look(&mut self, path: &str, folder: bool) -> Result<Entry> {
        match self.look_once(path, folder).await {
            Err(error) => self.sure(path, folder, error).await,
            entry => entry,
        }
    }

    /// Finds out whether something was refused because it is not there, from the folder that it should be in. A folder
    /// with this name is not the file that somebody asked for. About a link to a folder, some servers say nothing more
    /// than what is in the list.
    async fn sure(&mut self, path: &str, folder: bool, error: Error) -> Result<Entry> {
        let mut at = path;
        while let (Error::Refused(_), Some((parent, name))) = (&error, at.rsplit_once('/')) {
            match self.list_once(if parent.is_empty() { "/" } else { parent }, false).await {
                Ok(entries) => {
                    let found = entries.into_iter().find(|entry| entry.name == name);
                    return match found {
                        Some(entry) if at == path && !folder && !entry.folder => Ok(entry),
                        Some(_) if at != path || folder => Err(error),
                        _ => Err(Error::Absent),
                    };
                }
                Err(Error::Refused(_)) => at = parent,
                Err(other) => return Err(other),
            }
        }
        Err(error)
    }

    async fn list_once(&mut self, folder: &str, follow: bool) -> Result<Vec<Entry>> {
        if self.exact() {
            let lines = soon(self.stream.mlsd(Some(folder))).await?;
            return if lines.len() > MOST { Err(too_many()) } else { Ok(all_facts(&lines)) };
        }
        // Without going there first, a folder that does not exist looks like an empty one. It also avoids the many
        // ways in which servers understand spaces in this command.
        soon(self.stream.cwd(folder)).await?;
        // Files with a dot in front only show up with "-a". A server that takes this for a name finds nothing.
        let mut lines = soon(self.stream.list(Some("-a"))).await.unwrap_or_default();
        if lines.is_empty() {
            lines = soon(self.stream.list(None)).await?;
        }
        if lines.len() > MOST {
            return Err(too_many());
        }
        let parse = |line: &String| ListParser::parse_posix(line).or_else(|_| ListParser::parse_dos(line)).ok();
        let found: Vec<_> = lines.iter().filter_map(parse).filter(|file| possible(file.name())).collect();
        let (mut entries, mut links) = (Vec::with_capacity(found.len()), 0);
        for file in found {
            let (is_folder, size) = (file.is_directory(), file.size() as u64);
            // The time is only exact to the minute, and for older files to the day.
            let day = digits(file.modified())[..8].to_owned();
            let mut entry = Entry {
                name: file.name().to_owned(),
                folder: is_folder,
                size: if is_folder { 0 } else { size },
                modified: Some(file.modified()),
                mark: (!is_folder).then(|| Mark::digits(size, &day)),
            };
            // The list has the size and the time of the link, and every other answer those of the file behind it. For a
            // link to a folder there is no other answer, see `look`.
            if follow && file.is_symlink() {
                links += 1;
                if links <= LINKS {
                    let path = format!("{}/{}", folder.trim_end_matches('/'), entry.name);
                    match self.look_once(&path, false).await {
                        Ok(there) => entry = there,
                        Err(error @ Error::Unreachable(_)) => return Err(error),
                        Err(_) => {}
                    }
                }
            }
            entries.push(entry);
        }
        Ok(entries)
    }

    async fn look_once(&mut self, path: &str, folder: bool) -> Result<Entry> {
        let name = path.trim_end_matches('/').rsplit('/').next().unwrap_or(path);
        if self.exact() {
            let line = soon(self.stream.mlst(Some(path))).await?;
            let mut entry = facts(line.trim_start()).ok_or(Error::Absent)?;
            entry.name = name.to_owned();
            return if entry.folder == folder { Ok(entry) } else { Err(Error::Absent) };
        }
        if folder {
            soon(self.stream.cwd(path)).await?;
            return Ok(Entry { name: name.to_owned(), folder, size: 0, modified: None, mark: None });
        }
        let size = soon(self.stream.size(path)).await? as u64;
        let time = soon(self.stream.mdtm(path)).await?;
        let digits = time.strftime("%Y%m%d%H%M%S").to_string();
        Ok(Entry {
            name: name.to_owned(),
            folder,
            size,
            modified: moment(&digits),
            mark: Some(Mark::digits(size, &digits)),
        })
    }

    async fn send(&mut self, file: &str, source: &Source, progress: &Progress) -> Result<()> {
        let mut transfer = soon(self.stream.put_with_stream(file)).await?;
        let mut rest: Bytes = source.content().clone();
        while !rest.is_empty() {
            let piece = rest.split_to(rest.len().min(PIECE));
            progress.turn(piece.len(), || {}).await;
            soon(transfer.write_all(&piece)).await?;
            progress.add(piece.len() as u64);
        }
        soon(transfer.finish()).await?;
        if let Some(time) = source.modified
            && self.can("MFMT")
        {
            let _ = soon(self.stream.custom_command(format!("MFMT {} {file}", digits(time)), &[Status::File])).await;
        }
        Ok(())
    }

    async fn swap(&mut self, new: &str, file: &str, replaces: bool) -> Result<()> {
        let refused = match soon(self.stream.rename(new, file)).await {
            Err(error @ Error::Refused(_)) if replaces => error,
            answer => return answer,
        };
        // Some servers never replace anything. Then the old one steps aside first, and comes back if something fails.
        let old = beside(file);
        soon(self.stream.rename(file, &old)).await.map_err(|_| refused)?;
        if let Err(error) = soon(self.stream.rename(new, file)).await {
            soon(self.stream.rename(old.as_str(), file)).await?;
            return Err(error);
        }
        let _ = soon(self.stream.rm(&old)).await;
        Ok(())
    }
}

/// Whether it is the name of something in this folder, and not a way out of it.
fn possible(name: &str) -> bool {
    !["", ".", ".."].contains(&name) && !name.contains('/')
}

fn all_facts(lines: &[String]) -> Vec<Entry> {
    lines.iter().filter_map(|line| facts(line)).filter(|entry| possible(&entry.name)).collect()
}

/// One line of the newer commands: `type=file;size=5;modify=20270101093000; Name of the file`.
fn facts(line: &str) -> Option<Entry> {
    let (facts, name) = line.split_once(' ')?;
    let fact = |wanted: &str| {
        let mut all = facts.split(';').filter_map(|fact| fact.split_once('='));
        all.find(|(name, _)| name.eq_ignore_ascii_case(wanted)).map(|(_, value)| value)
    };
    let kind = fact("type")?.to_ascii_lowercase();
    let folder = kind == "dir";
    if !folder && kind != "file" {
        return None;
    }
    let size = if folder { 0 } else { fact("size").and_then(|size| size.parse().ok()).unwrap_or(0) };
    let time = fact("modify").unwrap_or("").split('.').next().unwrap_or("").to_owned();
    Some(Entry {
        name: name.to_owned(),
        folder,
        size,
        modified: moment(&time),
        mark: (!folder).then(|| Mark::digits(size, &time)),
    })
}

/// Year, month, day, hour, minute and second, all in one number, in world time.
fn moment(digits: &str) -> Option<SystemTime> {
    let part = |range: Range<usize>| digits.get(range)?.parse::<i64>().ok();
    let (year, month, day) = (part(0..4)?, part(4..6)?, part(6..8)?);
    let (hour, minute, second) = (part(8..10)?, part(10..12)?, part(12..14)?);
    // Days since 1970, counted in years that begin in March, so that the day that is sometimes missing comes last.
    let shifted = if month > 2 { year } else { year - 1 };
    let days = 365 * shifted + shifted / 4 - shifted / 100 + shifted / 400 + (153 * ((month + 9) % 12) + 2) / 5 + day
        - 1
        - 719_468;
    let seconds = u64::try_from(((days * 24 + hour) * 60 + minute) * 60 + second).ok()?;
    Some(UNIX_EPOCH + Duration::from_secs(seconds))
}

fn digits(time: SystemTime) -> String {
    let seconds = time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let (days, rest) = (seconds / 86_400 + 719_468, seconds % 86_400);
    let era = days / 146_097;
    let of_era = days % 146_097;
    let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let shifted = (5 * of_year + 2) / 153;
    let day = of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 { shifted + 3 } else { shifted - 9 };
    let year = year + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}{:02}{:02}{:02}", rest / 3600, rest / 60 % 60, rest % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_survive_the_way_there_and_back() {
        for (seconds, text) in [
            (0, "19700101000000"),
            (951_782_400, "20000229000000"),
            (1_798_761_599, "20261231235959"),
            (1_798_761_600, "20270101000000"),
        ] {
            let time = UNIX_EPOCH + Duration::from_secs(seconds);
            assert_eq!(digits(time), text);
            assert_eq!(moment(text), Some(time));
        }
        assert_eq!(moment("2027"), None);
    }

    #[test]
    fn a_line_says_everything_about_a_file() {
        let entry = facts("Type=file;Size=5;Modify=20270101093000.123;UNIX.mode=0644; Two  spaces.txt").unwrap();
        assert_eq!((entry.name.as_str(), entry.folder, entry.size), ("Two  spaces.txt", false, 5));
        assert_eq!(entry.mark, Some(Mark::digits(5, "20270101093000")));
        assert!(facts("type=dir;modify=20270101093000; Notes").unwrap().folder);
        assert_eq!(facts("type=cdir;modify=20270101093000; ."), None);
        assert_eq!(facts("nonsense"), None);
        // A name of a file with a new line in it looks like this, and it would lead out of the folder.
        let lines =
            ["type=dir; ..", "type=dir; .", "type=dir; ", "type=file;size=1; ../a", "type=dir; /a", "type=dir; a"];
        let found = all_facts(&lines.map(str::to_owned));
        assert_eq!(found.iter().map(|entry| entry.name.as_str()).collect::<Vec<_>>(), ["a"]);
    }
}
