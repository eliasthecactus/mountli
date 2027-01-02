//! Every storage that speaks HTTP, through OpenDAL.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
    sync::Arc,
    time::Duration,
};

use futures_util::{StreamExt, TryStreamExt, stream};
use opendal::{Buffer, EntryMode, ErrorKind, HttpTransporter, Metadata, Operator, services};
use serde::{Deserialize, Serialize};

use crate::{
    AWAY, Entry, Error, Expect, Guard, MOST, Mark, Pieces, Progress, Provider, Result, Secrets, Source, Space, Target,
    beside, cloud, documents,
    drive::Drive,
    http::{Extra, LATER, Transport, base64},
    locks::Locks,
    oauth::{Access, Tokens},
    onedrive,
    properties::Properties,
    sharepoint::Library,
    too_many,
    trash::{self, Bin, Trash},
    versions::{self, History, Version},
    watch::Watch,
};

/// Up to this size, a file is sent in one request.
const WHOLE: u64 = 16 << 20;
/// The parts of a bigger file, if the server takes parts.
const PART: u64 = 8 << 20;
/// Amazon takes at most 10,000 parts.
const PARTS: u64 = 9_000;
/// For bigger files it is worth asking whether they are welcome before they are sent.
pub const WORTH_ASKING: u64 = 1 << 20;

/// The sign for a folder that is still on its way. It is hidden like everything that is not finished.
const MOVING: &str = ".mountli-moving";
/// How often a folder is looked at again because somebody else works in it while it moves.
const ROUNDS: usize = 5;
/// Files that are copied or deleted at the same time.
const AT_ONCE: usize = 8;

/// How many names are tried for a folder that comes back and finds its own one taken.
const SECOND_NAMES: usize = 20;
/// How many seconds somebody waits until something that came back can be seen.
const HIDDEN: usize = 20;

/// What the sign says: where the folder comes from, and the version and size of every file when it began.
#[derive(Serialize, Deserialize)]
struct Moving {
    from: String,
    files: HashMap<String, (Option<Mark>, u64)>,
}

/// How a service tells versions apart.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum By {
    Etag,
    /// Google Cloud Storage counts versions, and compares only those numbers.
    Number,
    Time,
}

#[derive(Clone, Debug)]
pub struct Dal {
    operator: Operator,
    transport: Transport,
    by: By,
    /// The new file is written next to the old one and then takes its place, because this service would show half a
    /// file otherwise.
    beside: bool,
    /// There are only files with long names, and no real folders.
    flat: bool,
    /// Only for WebDAV.
    properties: Option<Properties>,
    /// The same, and shared by all copies.
    locks: Option<Arc<Locks>>,
    /// Only for a Nextcloud.
    history: Option<History>,
    bin: Option<Bin>,
    /// Only for the three services with a page for the login.
    drive: Option<Drive>,
}

impl std::fmt::Debug for Transport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Transport")
    }
}

/// Only what belongs to the key of a service account. Google has other kinds of such files, and those can name a file, a
/// variable or a program of this computer, whose content then goes to any address. Somebody else may have made this one.
fn google_key(file: &str) -> Result<String> {
    #[derive(Serialize, Deserialize)]
    struct Key {
        r#type: String,
        client_email: String,
        private_key: String,
    }
    let key = serde_json::from_str::<Key>(file).ok().filter(|key| key.r#type == "service_account");
    let key = key.ok_or_else(|| Error::Address("this is not the key file of a service account".to_owned()))?;
    serde_json::to_string(&key).map_err(|error| Error::Here(error.to_string()))
}

impl Dal {
    pub fn new(target: &Target, secrets: &Secrets, access: &Access) -> Result<Self> {
        // Parts of a big file are sent next to each other, on the runtime that is already there.
        opendal::install_default();
        let folder = target.folder();
        let mut by = By::Time;
        let mut beside = false;
        let mut flat = false;
        let (mut properties, mut history, mut locks, mut bin) = (None, None, None, None);
        let operator = match target.provider {
            Provider::WebDav => {
                let address = target.need("address")?.trim_end_matches('/');
                let mut service = services::Webdav::default().endpoint(address).root(&folder);
                if !target.get("user").is_empty() {
                    service = service.username(target.get("user")).password(secrets.get("password"));
                }
                by = By::Etag;
                // Nextcloud and ownCloud never show half a file, and a file that is moved there would lose its
                // history and everybody it is shared with.
                beside = !address.contains("/remote.php/");
                let (user, password) = (target.get("user"), secrets.get("password"));
                let about = Properties::new(address, &folder, user, password)?;
                history = History::new(address, &about, user, password)?;
                locks = Some(Arc::new(Locks::new(about.clone())));
                bin = Bin::new(address, &folder, &about)?;
                properties = Some(about);
                Operator::new(service)?
            }
            Provider::S3 => {
                let region = match target.get("region") {
                    "" => "us-east-1",
                    region => region,
                };
                let mut service = services::S3::default()
                    .bucket(target.need("bucket")?)
                    .root(&folder)
                    .region(region)
                    .disable_config_load()
                    .disable_ec2_metadata();
                if !target.get("address").is_empty() {
                    service = service.endpoint(target.get("address").trim_end_matches('/'));
                }
                if target.get("address").is_empty() || target.get("style") == "host" {
                    service = service.enable_virtual_host_style();
                }
                // With half a login, the library would look for one of the computer itself, and use that one.
                service = if target.get("user").is_empty() || secrets.get("password").is_empty() {
                    service.skip_signature()
                } else {
                    service.access_key_id(target.get("user")).secret_access_key(secrets.get("password"))
                };
                (by, flat) = (By::Etag, true);
                Operator::new(service)?
            }
            Provider::Azure => {
                let account = target.need("account")?;
                let usual = format!("https://{account}.blob.core.windows.net");
                let address = if target.get("address").is_empty() { &usual } else { target.get("address") };
                let service = services::Azblob::default()
                    .account_name(account)
                    .container(target.need("container")?)
                    .endpoint(address)
                    .root(&folder);
                let key = secrets.get("password").trim();
                // A signature for shared access looks like the end of an address.
                let service = if key.is_empty() {
                    service.skip_signature()
                } else if key.contains("sig=") {
                    service.sas_token(key.trim_start_matches('?'))
                } else {
                    service.account_key(key)
                };
                (by, flat) = (By::Etag, true);
                Operator::new(service)?
            }
            Provider::Gcs => {
                let mut service = services::Gcs::default()
                    .bucket(target.need("bucket")?)
                    .root(&folder)
                    .disable_config_load()
                    .disable_vm_metadata();
                if !target.get("address").is_empty() {
                    service = service.endpoint(target.get("address"));
                }
                service = match secrets.get("password") {
                    "" => service.skip_signature(),
                    // The library wants it in this form.
                    key => service.credential(&base64(google_key(key)?.as_bytes())),
                };
                (by, flat) = (By::Number, true);
                Operator::new(service)?
            }
            Provider::Swift => {
                let or = |name, usual| if target.get(name).is_empty() { usual } else { target.get(name) };
                let service = services::Swift::default()
                    .auth_url(target.need("address")?)
                    .username(target.need("user")?)
                    .password(secrets.get("password"))
                    .user_domain_name(or("domain", "Default"))
                    .project_name(target.need("project")?)
                    .project_domain_name(or("domain", "Default"))
                    .container(target.need("container")?)
                    .root(&folder);
                flat = true;
                Operator::new(service)?
            }
            Provider::Seafile => Operator::new(
                services::Seafile::default()
                    .endpoint(target.need("address")?)
                    .username(target.need("user")?)
                    .password(secrets.get("password"))
                    .repo_name(target.need("library")?)
                    .root(&folder),
            )?,
            Provider::Koofr => Operator::new(
                services::Koofr::default()
                    .endpoint(if target.get("address").is_empty() {
                        "https://app.koofr.net"
                    } else {
                        target.get("address")
                    })
                    .email(target.need("user")?)
                    .password(secrets.get("password"))
                    .root(&folder),
            )?,
            Provider::PCloud => Operator::new(
                services::Pcloud::default()
                    .endpoint(if target.get("region") == "us" {
                        "https://api.pcloud.com"
                    } else {
                        "https://eapi.pcloud.com"
                    })
                    .username(target.need("user")?)
                    .password(secrets.get("password"))
                    .root(&folder),
            )?,
            // These three get their keys from `Tokens`.
            Provider::Dropbox => Operator::new(services::Dropbox::default().access_token(LATER).root(&folder))?,
            Provider::GoogleDrive => Operator::new(services::Gdrive::default().access_token(LATER).root(&folder))?,
            Provider::OneDrive => {
                by = By::Etag;
                Operator::new(services::Onedrive::default().access_token(LATER).root(&folder))?
            }
            Provider::Sftp | Provider::Ftp | Provider::Smb | Provider::Local => {
                return Err(Error::Address("this does not speak HTTP".to_owned()));
            }
        };
        let by_browser = matches!(target.provider, Provider::Dropbox | Provider::GoogleDrive | Provider::OneDrive);
        let tokens = if by_browser { Some(Tokens::new(target, secrets, access)?) } else { None };
        let mut transport = Transport::new(tokens)?;
        if target.provider == Provider::OneDrive && !target.get("site").is_empty() {
            transport = transport.inside(Library::new(target.get("site"))?);
        }
        if target.provider == Provider::Swift {
            transport = transport.staying()?;
        }
        let drive = by_browser.then(|| Drive::new(target.provider, transport.clone(), folder));
        let context = operator.base_context().with_http_transport(HttpTransporter::new(transport.clone()));
        Ok(Self {
            operator: operator.with_context(context),
            transport,
            by,
            beside,
            flat,
            properties,
            locks,
            history,
            bin,
            drive,
        })
    }

    pub fn locks(&self) -> Option<&Locks> {
        self.locks.as_deref()
    }

    /// Who has locked the file is not in the answer of the server. It is worth a question, because a person wants to
    /// know whom to ask.
    async fn named<T>(&self, file: &str, answer: Result<T>) -> Result<T> {
        match (answer, &self.locks) {
            (Err(Error::Locked(_)), Some(locks)) => Err(Error::Locked(locks.who(file).await)),
            (answer, _) => answer,
        }
    }

    /// Before something moves or goes, this device gives its locks back. Nobody else has any in there.
    async fn release(&self, path: &str) {
        if let Some(locks) = &self.locks {
            locks.release(path).await;
        }
    }

    /// Dropbox needs more than OpenDAL does for it.
    fn dropbox(&self) -> Option<&Drive> {
        self.drive.as_ref().filter(|drive| drive.provider == Provider::Dropbox)
    }

    /// For big files, OneDrive and Google need more as well.
    fn onedrive(&self) -> Option<&Drive> {
        self.drive.as_ref().filter(|drive| drive.provider == Provider::OneDrive)
    }

    /// Whether this only stands for a document on the website of Google.
    async fn document(&self, file: &str) -> Result<bool> {
        match self.google().filter(|_| documents::ending(file).is_some()) {
            Some(drive) => Ok(documents::is_one(&drive.google_file(file).await?)),
            None => Ok(false),
        }
    }

    fn google(&self) -> Option<&Drive> {
        self.drive.as_ref().filter(|drive| drive.provider == Provider::GoogleDrive)
    }

    pub fn guard(&self) -> Guard {
        if self.dropbox().is_some() {
            return Guard::Server;
        }
        let can = self.operator.info().capability();
        let server = match self.by {
            By::Etag => can.write_with_if_match(),
            By::Number => can.write_with_if_version_match(),
            By::Time => false,
        };
        if server && !self.beside { Guard::Server } else { Guard::Look }
    }

    fn mark(&self, about: &Metadata) -> Mark {
        let own = match self.by {
            By::Etag => about.etag(),
            By::Number => about.version(),
            By::Time => None,
        };
        own.and_then(Mark::server)
            .unwrap_or_else(|| Mark::time(about.content_length(), about.last_modified().map(Into::into)))
    }

    fn entry(&self, name: &str, about: &Metadata) -> Entry {
        let folder = about.mode() == EntryMode::DIR;
        Entry {
            name: name.trim_matches('/').to_owned(),
            folder,
            size: if folder { 0 } else { about.content_length() },
            modified: about.last_modified().map(Into::into),
            mark: (!folder).then(|| self.mark(about)),
        }
    }

    /// A Nextcloud with locks, which needs more questions.
    async fn cloud(&self) -> Result<Option<&Properties>> {
        match (&self.properties, &self.locks) {
            (Some(server), Some(locks)) if server.top().is_some() => Ok(locks.offered().await?.then_some(server)),
            _ => Ok(None),
        }
    }

    pub async fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        if let Some(server) = self.cloud().await? {
            return cloud::list(server, folder).await;
        }
        let folder = as_folder(folder);
        let mut entries = Vec::new();
        let mut exists = false;
        let mut found = self.operator.lister(&folder).await?;
        while let Some(entry) = found.try_next().await? {
            // A server lists the folder itself as well.
            if entry.path().trim_matches('/') == folder.trim_matches('/') {
                exists = true;
            } else if entries.len() >= MOST {
                return Err(too_many());
            } else {
                entries.push(self.entry(entry.name(), entry.metadata()));
            }
        }
        // OpenDAL reports a folder that does not exist as an empty one. Believing that could look like a deletion.
        // Only the top of a bucket may really be empty without existing.
        if entries.is_empty() && !exists && !(self.flat && folder == "/") {
            self.operator.stat(&folder).await?;
        }
        Ok(entries)
    }

    pub async fn look(&self, path: &str, folder: bool) -> Result<Entry> {
        let asked = if folder { as_folder(path) } else { path.to_owned() };
        if let Some(server) = self.cloud().await? {
            let entry = cloud::look(server, &asked).await?;
            return if entry.folder == folder {
                Ok(Entry { name: name(path).to_owned(), ..entry })
            } else {
                Err(Error::Absent)
            };
        }
        let about = match self.operator.stat(&asked).await.map_err(Error::from) {
            // Other programs create no folders in such a storage, only files that have a folder in their name.
            Err(Error::Absent) if folder && self.flat => {
                let first = self.operator.lister_with(&asked).limit(1).await?.try_next().await?;
                let folder = |_| Entry { name: name(path).to_owned(), folder, size: 0, modified: None, mark: None };
                return first.map(folder).ok_or(Error::Absent);
            }
            about => about?,
        };
        if folder != about.is_dir() {
            return Err(Error::Absent);
        }
        Ok(self.entry(name(path), &about))
    }

    /// The same version under the mark that it has now, if that is another one: somebody has locked the file, or given it
    /// back.
    async fn renewed(&self, file: &str, mark: &Mark) -> Option<Mark> {
        mark.content()?;
        self.look(file, false).await.ok()?.mark.filter(|now| now.renews(mark))
    }

    pub async fn stream(&self, file: &str, range: Range<u64>, mark: Option<&Mark>) -> Result<Pieces> {
        let Some(mark) = mark.filter(|mark| mark.content().is_some()) else {
            return self.pieces(file, range, mark).await;
        };
        // Whether the server refuses it may only turn out with the first piece.
        let first = async |mark| {
            let mut pieces = self.pieces(file, range.clone(), Some(mark)).await?;
            let first = pieces.next().await.transpose()?;
            Ok(stream::iter(first.map(Ok)).chain(pieces).boxed())
        };
        match first(mark).await {
            Err(Error::Changed) => match self.renewed(file, mark).await {
                Some(now) => first(&now).await,
                None => Err(Error::Changed),
            },
            answer => answer,
        }
    }

    async fn pieces(&self, file: &str, range: Range<u64>, mark: Option<&Mark>) -> Result<Pieces> {
        let can = self.operator.info().capability();
        let mut options = self.operator.reader_with(file);
        let mut compare = None;
        match mark {
            Some(mark) if mark.strong() && self.by == By::Etag && can.read_with_if_match() => {
                options = options.if_match(&mark.quoted());
            }
            Some(mark) if mark.strong() && self.by == By::Number && can.read_with_version() => {
                options = options.version(mark.as_str());
            }
            // The server cannot compare this one, so somebody has to look. That happens at the same time and costs
            // no time.
            Some(mark) => compare = Some(Expect::Same(mark.clone())),
            None => {}
        }
        let pieces = async {
            match self.dropbox() {
                Some(dropbox) => dropbox.read(file, Some(range)).await,
                None => Ok(options.await?.into_bytes_stream(range).await?.map_err(Error::from).boxed()),
            }
        };
        let same = async {
            match &compare {
                Some(expect) => self.check(file, expect).await,
                None => Ok(()),
            }
        };
        let (pieces, same) = futures_util::join!(pieces, same);
        same?;
        pieces
    }

    pub async fn space(&self) -> Result<Option<Space>> {
        match &self.properties {
            Some(properties) => properties.space().await,
            None => Ok(None),
        }
    }

    pub async fn watch(&self) -> Result<Option<Watch>> {
        match (&self.drive, &self.properties) {
            (Some(drive), _) => Watch::of_drive(drive.clone()).await.map(Some),
            (_, Some(properties)) if properties.top().is_some() => Watch::of_cloud(properties.clone()).await.map(Some),
            _ => Ok(None),
        }
    }

    pub async fn versions(&self, file: &str) -> Result<Vec<Version>> {
        if let Some(drive) = &self.drive {
            return drive.list(file).await;
        }
        let now = self.operator.stat(file).await?;
        if let Some(history) = &self.history {
            return history.list(file, now.last_modified().map(Into::into)).await;
        }
        if !self.operator.info().capability().list_with_versions() {
            return Err(versions::none());
        }
        let mut found = self.operator.lister_with(file).versions(true).recursive(true).await?;
        let mut versions = Vec::new();
        // The question is for everything that starts with this name, and the file itself comes first.
        while let Some(entry) = found.try_next().await? {
            let about = entry.metadata();
            if entry.path().trim_start_matches('/') != file.trim_start_matches('/') {
                break;
            }
            let current = about.is_current() == Some(true) || about.version() == now.version();
            if let Some(id) = about.version().filter(|_| !current && !about.is_deleted()) {
                let modified = about.last_modified().map(Into::into);
                versions.push(Version { id: id.to_owned(), size: about.content_length(), modified });
            }
        }
        Ok(versions::sorted(versions))
    }

    pub async fn version(&self, file: &str, version: &Version) -> Result<Pieces> {
        match (&self.history, &self.drive) {
            (Some(history), _) => history.stream(file, version).await,
            (_, Some(drive)) => drive.stream(file, version).await,
            _ => versions::pieces(self.operator.reader_with(file).version(&version.id).await?, version.size).await,
        }
    }

    /// Whether the server keeps what is deleted. That of OneDrive can only be seen on its website.
    pub fn throws_away(&self) -> bool {
        self.bin.is_some() || self.drive.is_some()
    }

    pub async fn trash(&self) -> Result<Trash> {
        match (&self.bin, self.dropbox(), self.google()) {
            (Some(bin), ..) => bin.list().await,
            (_, Some(dropbox), _) => dropbox.dropbox_trash().await,
            (.., Some(google)) => google.google_trash().await,
            _ => Err(Error::NoTrash),
        }
    }

    pub async fn recover(&self, id: &str) -> Result<String> {
        let back = match (&self.bin, self.dropbox(), self.google()) {
            (Some(bin), ..) => bin.recover(id).await?,
            (_, Some(dropbox), _) => dropbox.recover_dropbox(id).await?,
            (.., Some(google)) => google.recover_google(id).await?,
            _ => return Err(Error::NoTrash),
        };
        let path = |name: &str| format!("{}/{name}", back.place.trim_end_matches('/'));
        if back.name.starts_with(AWAY) {
            // Nobody sees such a name. If this fails, everybody does after an hour.
            for count in 0..SECOND_NAMES {
                let name = if count == 0 { &back.wanted } else { &trash::beside(&back.wanted, back.folder, count) };
                match self.rename(&path(&back.name), &path(name), back.folder).await {
                    Ok(()) => return Ok(path(name)),
                    Err(Error::Exists) => {}
                    Err(error) => return Err(error),
                }
            }
            return Err(Error::Exists);
        }
        let path = path(&back.name);
        if self.google().is_some() {
            // For a quarter of a minute, OpenDAL hides what it has deleted itself.
            for _ in 0..HIDDEN {
                if self.look(&path, back.folder).await != Err(Error::Absent) {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
        Ok(path)
    }

    /// A whole file, for somebody who does not know its size.
    pub async fn whole(&self, file: &str) -> Result<Pieces> {
        if let Some(dropbox) = self.dropbox() {
            return dropbox.read(file, None).await;
        }
        Ok(self.operator.reader(file).await?.into_bytes_stream(..).await?.map_err(Error::from).boxed())
    }

    /// Whether the file is still what the person saw who changed it.
    async fn check(&self, file: &str, expect: &Expect) -> Result<()> {
        expect.check(self.look(file, false).await)
    }

    pub async fn replace(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<Entry> {
        let held = self.locks.as_ref().is_some_and(|locks| locks.token(file).is_some());
        let renewed = match expect {
            // The server would only refuse it after everything has arrived.
            Expect::Same(mark) if held || source.size() > WORTH_ASKING => self.renewed(file, mark).await,
            _ => None,
        };
        let renewed = renewed.map(Expect::Same);
        let expect = renewed.as_ref().unwrap_or(expect);
        let mut answer = self.put(file, expect, source, progress).await;
        if let (Err(Error::Changed), Expect::Same(mark)) = (&answer, expect)
            && let Some(now) = self.renewed(file, mark).await
        {
            progress.restart();
            answer = self.put(file, &Expect::Same(now), source, progress).await;
        }
        if let Some(locks) = self.locks.as_ref().filter(|locks| locks.token(file).is_some())
            && matches!(answer, Err(Error::Changed | Error::Exists | Error::Locked(_)))
            && !locks.lasts(file).await
        {
            // The lock has run out, and the server refused because of that. It says nothing about the file.
            progress.restart();
            answer = self.put(file, expect, source, progress).await;
        }
        if let Some(locks) = self.locks.as_ref().filter(|_| answer.is_ok()) {
            locks.filled(file);
        }
        if let Some(locks) = self.locks.as_ref().filter(|locks| self.beside && locks.token(file).is_some()) {
            // On many servers, the lock goes together with the file that was replaced.
            let _ = locks.lock(file).await;
        }
        self.named(file, answer).await
    }

    async fn put(&self, file: &str, expect: &Expect, source: &Source, progress: &Progress) -> Result<Entry> {
        if let Some(dropbox) = self.dropbox() {
            dropbox.save(file, expect, source, progress).await?;
            return self.arrived(file, source).await;
        }
        if matches!(expect, Expect::Same(_)) && self.document(file).await? {
            return Err(Error::Refused("this document can only be changed in the browser".to_owned()));
        }
        let can = self.operator.info().capability();
        let server = !self.beside
            && match expect {
                Expect::Absent => can.write_with_if_not_exists(),
                Expect::Same(mark) => mark.strong() && self.guard() == Guard::Server,
            };
        if !server || source.size() > WORTH_ASKING {
            self.check(file, expect).await?;
        }
        let only_if = match expect {
            Expect::Same(mark) if mark.strong() && self.by == By::Etag => Some(mark.quoted()),
            _ => None,
        };
        let token = self.locks.as_ref().and_then(|locks| locks.token(file));
        let mut extra = Extra { progress: progress.clone(), modified: source.modified, ..Extra::default() };
        if !self.beside {
            extra.token.clone_from(&token);
        }
        let operator = self.with(extra);
        let written = if self.beside {
            let new = beside(file);
            // The lock belongs to the old file. A server refuses its secret for any other name.
            let last = self.with(Extra { only_if, token, ..Extra::default() });
            let result = self.swap(&operator, &last, &new, file, expect, source).await;
            if result.is_err() {
                // It is only in the way. If this fails as well, it is removed some other day.
                let _ = self.operator.delete(&new).await;
            }
            result?;
            None
        } else if let Some(drive) = self.onedrive() {
            let sent = if source.size() > onedrive::AT_ONCE {
                drive.save_big(file, expect, source, progress).await
            } else {
                drive.save_small(file, expect, source, progress).await
            };
            if sent == Err(Error::Changed) {
                // The same answer stands for "it is another one" and for "it is gone".
                self.look(file, false).await?;
            }
            sent?
        } else if let Some(drive) = self.google().filter(|_| source.size() > onedrive::AT_ONCE)
            // Two new files with the same name stay next to each other, so nothing can be replaced there.
            && matches!(expect, Expect::Same(_))
        {
            drive.save_over(file, expect, source, progress).await?;
            None
        } else {
            let condition = server.then_some(expect);
            let written = match send(&operator, file, condition, self.by, source).await {
                Ok(written) => written,
                Err(error) => {
                    let error = expect.meant(error);
                    if error == Error::Changed {
                        // The same answer stands for "it is another one" and for "it is gone".
                        self.look(file, false).await?;
                    }
                    return Err(error);
                }
            };
            match self.by {
                By::Etag => written.etag().and_then(Mark::server),
                By::Number => written.version().and_then(Mark::server),
                By::Time => None,
            }
        };
        let mut entry = match &written {
            Some(mark) if self.onedrive().is_some() => {
                let now = self.look(file, false).await?;
                // At work, Microsoft writes something into every document of Office while it stores it. The file is
                // complete, and has another size from then on.
                let ours = now.mark.as_ref().is_some_and(|now| now.bare() == mark.bare());
                Entry { size: if ours { now.size } else { source.size() }, ..now }
            }
            _ => self.arrived(file, source).await?,
        };
        // Somebody may already have replaced it again. Then their mark must not be taken for ours.
        if let Some(mark) = written.filter(Mark::strong)
            && entry.mark.as_ref().is_none_or(|found| found.bare() != mark.bare())
        {
            entry.mark = Some(mark);
        }
        Ok(entry)
    }

    async fn arrived(&self, file: &str, source: &Source) -> Result<Entry> {
        let entry = self.look(file, false).await?;
        if entry.size == source.size() {
            Ok(entry)
        } else {
            Err(Error::Unreachable("the file did not arrive completely".to_owned()))
        }
    }

    fn with(&self, extra: Extra) -> Operator {
        let transport = HttpTransporter::new(self.transport.with(extra));
        self.operator.clone().with_context(self.operator.context().clone().with_http_transport(transport))
    }

    async fn swap(
        &self,
        operator: &Operator,
        last: &Operator,
        new: &str,
        file: &str,
        expect: &Expect,
        source: &Source,
    ) -> Result<()> {
        send(operator, new, None, self.by, source).await?;
        if self.look(new, false).await?.size != source.size() {
            return Err(Error::Unreachable("the file did not arrive completely".to_owned()));
        }
        self.check(file, expect).await?;
        let absent = matches!(expect, Expect::Absent) && last.info().capability().rename_with_if_not_exists();
        last.rename_with(new, file).if_not_exists(absent).await.map_err(|error| expect.meant(error))
    }

    pub fn moves_folders(&self) -> bool {
        !self.flat && self.operator.info().capability().rename()
    }

    pub async fn rename(&self, from: &str, to: &str, folder: bool) -> Result<()> {
        self.release(from.trim_end_matches('/')).await;
        let answer = self.give_name(from, to, folder).await;
        self.named(from, answer).await
    }

    async fn give_name(&self, from: &str, to: &str, folder: bool) -> Result<()> {
        let can = self.operator.info().capability();
        let (from, to) = (from.trim_end_matches('/'), to.trim_end_matches('/'));
        if !can.rename() {
            return if folder { self.move_all(from, to).await } else { self.move_one(from, to).await };
        }
        if !can.rename_with_if_not_exists() {
            match self.look(to, folder).await {
                Err(Error::Absent) => {}
                Ok(_) => return Err(Error::Exists),
                Err(error) => return Err(error),
            }
        }
        let document = !folder && self.document(from).await?;
        if document && documents::ending(from) != documents::ending(to) {
            return Err(Error::Refused("the name of a document of Google keeps its end".to_owned()));
        }
        let operator = self.with(Extra { folder, document, ..Extra::default() });
        let result = operator.rename_with(from, to).if_not_exists(can.rename_with_if_not_exists()).await;
        result.map_err(|error| Expect::Absent.meant(error))
    }

    /// If somebody saves another version at this moment, there is no copy, and the answer is [`Error::Changed`].
    async fn copy(&self, from: &str, to: &str) -> Result<()> {
        match self.operator.copy(from, to).await {
            Ok(_) => Ok(()),
            Err(error) if error.kind() == ErrorKind::Conflict => Err(Error::Changed),
            Err(error) => Err(error.into()),
        }
    }

    /// A copy, and then the old one goes. Only the version that was copied, because somebody else may save another one
    /// at that moment.
    async fn move_one(&self, from: &str, to: &str) -> Result<()> {
        let before = self.look(from, false).await?;
        let mark = before.mark.as_ref();
        match self.look(to, false).await {
            Err(Error::Absent) => self.copy(from, to).await?,
            // An earlier attempt has come this far. And if not, nobody can tell them apart.
            Ok(there)
                if self.by == By::Etag
                    && matches!((&there.mark, mark), (Some(new), Some(old)) if new.strong() && new.same(old)) => {}
            Ok(_) => return Err(Error::Exists),
            Err(error) => return Err(error),
        }
        self.keep_folder(from).await?;
        let answer = self.delete_exactly(from, mark).await;
        if answer == Err(Error::Changed) {
            self.operator.delete(to).await?;
        }
        answer
    }

    /// Without real folders, every file in it gets a new name. This can take minutes, and it can stop at any point. So a
    /// sign in the new folder says that it is not complete yet. What is deleted in the old folder are only the versions
    /// that were copied. If somebody else goes on working in there, the old folder stays, with what is new.
    async fn move_all(&self, from: &str, to: &str) -> Result<()> {
        let (old, new, sign) = (as_folder(from), as_folder(to), format!("{to}/{MOVING}"));
        let begun = match self.operator.read(&sign).await.map_err(Error::from) {
            Ok(text) => serde_json::from_slice::<Moving>(&text.to_vec()).ok().filter(|begun| begun.from == from),
            Err(Error::Absent) => None,
            Err(error) => return Err(error),
        };
        let mut inside = self.everything(&old).await?;
        // Some storages keep the folders of files that are gone, and say nothing about them when they are asked what is
        // in there. So an earlier attempt may have left some, and only these names still tell where.
        let names =
            begun.as_ref().map_or_else(|| inside.keys().collect(), |begun| begun.files.keys().collect::<Vec<_>>());
        let known = folders(names.into_iter().map(String::as_str));
        if inside.is_empty() {
            if begun.is_some() {
                for folder in known {
                    self.operator.delete(&format!("{old}{folder}")).await?;
                }
                self.operator.delete(&sign).await?;
            }
            return Err(Error::Absent);
        }
        let mut copied = HashMap::new();
        // Two versions, and nobody knows which one is wanted. Both stay where they are.
        let mut stay = HashSet::new();
        if let Some(begun) = begun {
            let there = self.everything(&new).await?;
            for (name, entry) in inside.iter().filter(|(_, entry)| !entry.folder) {
                let (Some(copy), before) = (there.get(name), begun.files.get(name)) else { continue };
                let same = copy.mark.as_ref().is_some_and(|mark| mark.strong() && Some(mark) == entry.mark.as_ref());
                if same || before.is_some_and(|(mark, _)| *mark == entry.mark) {
                    copied.insert(name.clone(), entry.mark.clone());
                } else if copy.size != entry.size && before.is_none_or(|(_, size)| copy.size != *size) {
                    stay.insert(name.clone());
                }
            }
        } else {
            match self.look(to, true).await {
                Err(Error::Absent) => {}
                Ok(_) => return Err(Error::Exists),
                Err(error) => return Err(error),
            }
            let files = inside.iter().filter(|(_, entry)| !entry.folder);
            let files = files.map(|(name, entry)| (name.clone(), (entry.mark.clone(), entry.size))).collect();
            let text = serde_json::to_vec(&Moving { from: from.to_owned(), files });
            self.operator.write(&sign, text.map_err(|error| Error::Here(error.to_string()))?).await?;
        }
        for round in 1..=ROUNDS {
            let (folders, files): (Vec<_>, Vec<_>) = inside.into_iter().partition(|(_, entry)| entry.folder);
            for (name, _) in folders {
                self.operator.create_dir(&format!("{new}{name}")).await?;
            }
            let missing = |name: &String, entry: &Entry| copied.get(name) != Some(&entry.mark) && !stay.contains(name);
            let copies: Vec<_> = files
                .into_iter()
                .filter(|(name, entry)| missing(name, entry))
                .map(|(name, entry)| {
                    let (this, from, to) = (self.clone(), format!("{old}{name}"), format!("{new}{name}"));
                    async move {
                        match this.copy(&from, &to).await {
                            // Somebody has just deleted it.
                            Ok(()) | Err(Error::Absent) => Ok(Some((name, entry.mark))),
                            // The next round copies what is there then.
                            Err(Error::Changed) => Ok(None),
                            Err(error) => Err(error),
                        }
                    }
                })
                .collect();
            let done = stream::iter(copies).buffer_unordered(AT_ONCE).try_collect::<Vec<_>>().await?;
            copied.extend(done.into_iter().flatten());
            inside = self.everything(&old).await?;
            let missing = |name: &String, entry: &Entry| copied.get(name) != Some(&entry.mark) && !stay.contains(name);
            if round < ROUNDS && inside.iter().any(|(name, entry)| !entry.folder && missing(name, entry)) {
                continue;
            }
            self.keep_folder(from).await?;
            self.delete_copied(&old, inside, &copied, &known).await?;
            inside = self.everything(&old).await?;
            if inside.keys().all(|name| stay.contains(name)) {
                break;
            }
        }
        Ok(self.operator.delete(&sign).await?)
    }

    /// The files of which there is a copy now, and the folders that have nothing else in them.
    async fn delete_copied(
        &self,
        old: &str,
        inside: HashMap<String, Entry>,
        copied: &HashMap<String, Option<Mark>>,
        known: &[String],
    ) -> Result<()> {
        let folders = folders(inside.keys().chain(known).map(String::as_str));
        let files = inside.into_iter().filter(|(_, entry)| !entry.folder);
        let (files, others): (Vec<_>, Vec<_>) = files.partition(|(name, entry)| copied.get(name) == Some(&entry.mark));
        let files: Vec<_> = files
            .into_iter()
            .map(|(name, entry)| {
                let (this, path) = (self.clone(), format!("{old}{name}"));
                async move {
                    match this.delete_exactly(&path, entry.mark.as_ref()).await {
                        // The next look finds out.
                        Ok(()) | Err(Error::Absent | Error::Changed) => Ok(()),
                        Err(error) => Err(error),
                    }
                }
            })
            .collect();
        stream::iter(files).buffer_unordered(AT_ONCE).try_collect::<()>().await?;
        for folder in folders {
            if !others.iter().any(|(name, _)| name.starts_with(&folder)) {
                self.operator.delete(&format!("{old}{folder}")).await?;
            }
        }
        Ok(())
    }

    /// Only this version. If the server cannot compare, somebody has to look right before.
    async fn delete_exactly(&self, file: &str, mark: Option<&Mark>) -> Result<()> {
        let renewed = match mark {
            Some(mark) => self.renewed(file, mark).await,
            None => None,
        };
        let mark = renewed.as_ref().or(mark);
        let can = self.operator.info().capability();
        match mark {
            Some(mark) if mark.strong() && self.by == By::Etag && can.delete_with_if_match() => {
                self.operator.delete_with(file).if_match(&mark.quoted()).await?;
            }
            Some(mark) if mark.strong() && self.by == By::Number && can.delete_with_if_version_match() => {
                self.operator.delete_with(file).if_version_match(mark.as_str()).await?;
            }
            Some(mark) => {
                self.check(file, &Expect::Same(mark.clone())).await?;
                self.operator.delete(file).await?;
            }
            None => self.operator.delete(file).await?,
        }
        Ok(())
    }

    /// Everything in a folder and below, with the path from there. The folder itself has an empty one.
    async fn everything(&self, folder: &str) -> Result<HashMap<String, Entry>> {
        let found = self.operator.list_with(folder).recursive(true).await?;
        let below = found.iter().filter_map(|entry| {
            let path = entry.path().trim_start_matches('/').strip_prefix(folder.trim_start_matches('/'))?;
            Some((path.to_owned(), self.entry(entry.name(), entry.metadata())))
        });
        Ok(below.collect())
    }

    pub async fn delete_file(&self, file: &str, mark: Option<&Mark>) -> Result<()> {
        self.release(file).await;
        let answer = self.drop_file(file, mark).await;
        self.named(file, answer).await
    }

    async fn drop_file(&self, file: &str, mark: Option<&Mark>) -> Result<()> {
        if let Some(mark) = mark {
            self.check(file, &Expect::Same(mark.clone())).await?;
        }
        if self.flat {
            self.keep_folder(file).await?;
        }
        self.delete_exactly(file, mark).await
    }

    /// A folder without real folders disappears together with its last file, unless there is something in its place.
    async fn keep_folder(&self, file: &str) -> Result<()> {
        match file.trim_start_matches('/').rsplit_once('/') {
            Some((folder, _)) => Ok(self.operator.create_dir(&as_folder(folder)).await?),
            None => Ok(()),
        }
    }

    pub async fn delete_folder(&self, folder: &str) -> Result<()> {
        self.release(folder.trim_end_matches('/')).await;
        let folder = as_folder(folder);
        if self.flat {
            self.keep_folder(folder.trim_end_matches('/')).await?;
        }
        if self.operator.info().capability().delete_with_recursive() {
            return Ok(self.operator.delete_with(&folder).recursive(true).await?);
        }
        let found = self.operator.list_with(&folder).recursive(true).await?;
        for entry in found.iter().filter(|entry| !entry.metadata().is_dir()) {
            self.operator.delete(entry.path()).await?;
        }
        let paths = found.iter().filter_map(|entry| entry.path().strip_prefix(folder.trim_start_matches('/')));
        for inside in folders(paths) {
            self.operator.delete(&format!("{folder}{inside}")).await?;
        }
        Ok(())
    }

    pub async fn create_folder(&self, folder: &str) -> Result<()> {
        Ok(self.operator.create_dir(&as_folder(folder)).await?)
    }
}

/// Every folder that these paths go through, and the one that they start in, which is empty. What is deep inside goes
/// first, so that whatever stops a deletion, it can be repeated. Some storages keep folders that nobody created.
fn folders<'a>(paths: impl Iterator<Item = &'a str>) -> Vec<String> {
    let mut folders = BTreeSet::from([String::new()]);
    for path in paths {
        folders.extend(path.match_indices('/').map(|(at, _)| path[..=at].to_owned()));
    }
    let mut folders: Vec<_> = folders.into_iter().collect();
    folders.sort_by_key(|folder| std::cmp::Reverse(folder.len()));
    folders
}

async fn send(
    operator: &Operator,
    file: &str,
    condition: Option<&Expect>,
    by: By,
    source: &Source,
) -> opendal::Result<Metadata> {
    let content = Buffer::from(source.content().clone());
    let in_parts = operator.info().capability().write_can_multi() && source.size() > WHOLE;
    if in_parts {
        let mut options = operator
            .writer_with(file)
            .chunk(PART.max(source.size().div_ceil(PARTS).next_multiple_of(1 << 20)) as usize)
            .concurrent(2);
        options = match condition {
            None => options,
            Some(Expect::Absent) => options.if_not_exists(true),
            Some(Expect::Same(mark)) if by == By::Number => options.if_version_match(mark.as_str()),
            Some(Expect::Same(mark)) => options.if_match(&mark.quoted()),
        };
        let mut writer = options.await?;
        let sent = async {
            writer.write(content).await?;
            writer.close().await
        };
        match sent.await {
            Ok(about) => Ok(about),
            Err(error) => {
                // Otherwise the parts stay in the bucket and cost money.
                let _ = writer.abort().await;
                Err(error)
            }
        }
    } else {
        let options = operator.write_with(file, content);
        match condition {
            None => options.await,
            Some(Expect::Absent) => options.if_not_exists(true).await,
            Some(Expect::Same(mark)) if by == By::Number => options.if_version_match(mark.as_str()).await,
            Some(Expect::Same(mark)) => options.if_match(&mark.quoted()).await,
        }
    }
}

fn as_folder(path: &str) -> String {
    format!("{}/", path.trim_end_matches('/'))
}

pub fn name(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use tokio::io::AsyncReadExt;

    use super::*;

    #[test]
    fn only_the_key_of_a_service_account_reaches_the_library() {
        let good =
            r#"{"type":"service_account","client_email":"a@example.ch","private_key":"k","token_uri":"https://a"}"#;
        let taken = serde_json::from_str::<serde_json::Value>(&google_key(good).unwrap()).unwrap();
        let wanted =
            serde_json::json!({ "type": "service_account", "client_email": "a@example.ch", "private_key": "k" });
        assert_eq!(taken, wanted, "nothing else of it is of use");
        let source =
            r#""audience":"x","subject_token_type":"x","token_url":"https://a","credential_source":{"file":"/f"}"#;
        for wrong in [
            format!(r#"{{"type":"external_account",{source}}}"#),
            format!(r#"{{"type":"external_account","client_email":"a","private_key":"k",{source}}}"#),
            format!(
                r#"{{"type":"service_account","type":"external_account","client_email":"a","private_key":"k",{source}}}"#
            ),
            r#"{"type":"authorized_user","client_id":"a","client_secret":"b","refresh_token":"c"}"#.to_owned(),
            r#"{"client_email":"a@example.ch","private_key":"k"}"#.to_owned(),
            "/etc/passwd".to_owned(),
        ] {
            assert!(matches!(google_key(&wrong), Err(Error::Address(_))), "{wrong}");
        }
    }

    /// A cloud machine has a login of its own. It is not meant for whoever leaves the key out.
    #[tokio::test]
    async fn without_a_key_nothing_of_this_computer_is_used() {
        for (provider, bucket) in [(Provider::S3, "bucket"), (Provider::Azure, "container")] {
            let server = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = format!("http://{}", server.local_addr().unwrap());
            let named = [("address", &*address), (bucket, "a"), ("account", "a"), ("user", "somebody")];
            let dal = Dal::new(&Target::new(provider, &named), &Secrets::default(), &Access::default()).unwrap();
            let asking = tokio::spawn(async move { dal.operator.stat("a").await });
            let mut head = Vec::new();
            let (mut stream, _) = server.accept().await.unwrap();
            while !head.ends_with(b"\r\n\r\n") {
                head.push(stream.read_u8().await.unwrap());
            }
            asking.abort();
            let head = String::from_utf8(head).unwrap().to_lowercase();
            assert!(head.starts_with("head /a") && !head.contains("authorization"), "{head}");
        }
    }
}
