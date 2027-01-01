//! What a mount needs from storage: list a folder, and read any part of a file. It never holds a whole file, because
//! on an iPhone there are about 20 MB for everything.

mod reader;

use std::{
    ops::Range,
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime},
};

use bytes::Bytes;
use futures_util::{Stream, StreamExt, TryStreamExt};
use opendal::{ErrorKind, HttpTransporter, Operator, layers::TimeoutLayer, services::Webdav};
use opendal_http_transport_reqwest::ReqwestTransport;

pub use reader::Reader;

/// No answer for this long means that the server is gone. A program that waits for a file gets its error after twice
/// this time at the latest, because everything is tried once more.
const PATIENCE: Duration = Duration::from_secs(15);
/// After that, everything else fails at once for this long. Systems ask again right after an error, and without this
/// each of those questions would wait for a server that is known to be gone.
const REST: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("There is no such file or folder.")]
    Absent,
    #[error("The server does not accept the login.")]
    Login,
    #[error("The server refuses this.")]
    Refused,
    #[error("The server is not reachable: {0}")]
    Unreachable(String),
    #[error("This is not a usable address: {0}")]
    Address(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<opendal::Error> for Error {
    fn from(error: opendal::Error) -> Self {
        match error.kind() {
            ErrorKind::NotFound => Self::Absent,
            ErrorKind::PermissionDenied => Self::Login,
            ErrorKind::Unsupported => Self::Refused,
            ErrorKind::ConfigInvalid => Self::Address(error.to_string()),
            // Everything unknown counts as a server that is gone, never as a file that is gone.
            _ => Self::Unreachable(error.to_string()),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        match error.downcast::<opendal::Error>() {
            Ok(error) => error.into(),
            Err(error) => Self::Unreachable(error.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub folder: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// Who somebody is for a server.
pub struct Login<'a> {
    user: &'a str,
    password: &'a str,
}

impl<'a> Login<'a> {
    /// `None` without a user name: some servers let everybody in.
    pub fn new(user: &'a str, password: &'a str) -> Option<Self> {
        (!user.is_empty()).then_some(Self { user, password })
    }
}

/// One place with files. Cheap to clone.
///
/// Paths start with `/` and are written as people read them, without any encoding.
#[derive(Clone, Debug)]
pub struct Storage {
    operator: Operator,
    /// When the server last gave no answer.
    gone: Arc<Mutex<Option<Instant>>>,
}

impl Storage {
    pub fn webdav(address: &str, login: Option<Login>) -> Result<Self> {
        let mut service = Webdav::default().endpoint(address);
        if let Some(Login { user, password }) = login {
            service = service.username(user).password(password);
        }
        // Every location has connections of its own.
        let client = reqwest::Client::builder().connect_timeout(PATIENCE).pool_max_idle_per_host(2).build();
        let transport = ReqwestTransport::new(client.map_err(|error| Error::Unreachable(error.to_string()))?);
        let operator = Operator::new(service)?;
        let context = operator.base_context().with_http_transport(HttpTransporter::new(transport));
        let patience = TimeoutLayer::new().with_timeout(PATIENCE).with_io_timeout(PATIENCE);
        Ok(Self { operator: operator.with_context(context).layer(patience), gone: Arc::default() })
    }

    /// Everything in a folder. Tries once more after a problem with the connection, and only then.
    pub async fn list(&self, folder: &str) -> Result<Vec<Entry>> {
        self.rested()?;
        let answer = match self.list_once(folder).await {
            Err(Error::Unreachable(_)) => self.list_once(folder).await,
            answer => answer,
        };
        self.remember(answer)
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

    async fn list_once(&self, folder: &str) -> Result<Vec<Entry>> {
        let folder = format!("{}/", folder.trim_end_matches('/'));
        let mut entries = Vec::new();
        let mut exists = false;
        let mut found = self.operator.lister(&folder).await?;
        while let Some(entry) = found.try_next().await? {
            // A server lists the folder itself as well.
            if entry.path().trim_matches('/') == folder.trim_matches('/') {
                exists = true;
                continue;
            }
            let about = entry.metadata();
            entries.push(Entry {
                name: entry.name().trim_end_matches('/').to_owned(),
                folder: about.is_dir(),
                size: about.content_length(),
                modified: about.last_modified().map(Into::into),
            });
        }
        // OpenDAL reports a folder that does not exist as an empty one. Believing that could look like a deletion.
        if entries.is_empty() && !exists {
            self.operator.stat(&folder).await?;
        }
        Ok(entries)
    }

    /// A part of a file, piece by piece as it arrives.
    pub async fn stream(
        &self,
        file: &str,
        range: Range<u64>,
    ) -> Result<impl Stream<Item = Result<Bytes>> + Send + Unpin + use<>> {
        let reader = self.operator.reader(file).await?;
        Ok(reader.into_bytes_stream(range).await?.map_err(Error::from).boxed())
    }

    /// For a program that jumps around in a file. See [`Reader`].
    pub fn open(&self, file: &str, size: u64) -> Reader {
        Reader::new(self.clone(), file.to_owned(), size)
    }
}
