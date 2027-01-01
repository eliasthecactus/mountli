//! The storage of Mountli for Swift (Mac, iPhone) and Kotlin (Android).
//!
//! Every function waits until it is done, because the systems call it on threads that may wait. Content goes straight
//! into a file or comes in small pieces: on the iPhone there are about 20 MB for everything.

// UniFFI writes the functions that Swift and Kotlin call, and those are always unsafe. Nothing by hand is.
#![allow(unsafe_code)]

#[cfg(feature = "device")]
pub mod device;

use std::{
    fs::OpenOptions,
    io::{Seek, SeekFrom, Write},
    sync::{
        Arc, LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};

use futures_util::StreamExt;
use mountli_storage::{Provider, Reader, Secrets, Storage, Target};
use tokio::{runtime::Runtime, sync::Notify};

uniffi::setup_scaffolding!();

/// Two threads are enough for the network, and each of them costs memory.
static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    let mut runtime = tokio::runtime::Builder::new_multi_thread();
    runtime.worker_threads(2).thread_stack_size(512 * 1024).enable_all().build().expect("a system with threads")
});

#[derive(Debug, thiserror::Error, uniffi::Error)]
#[uniffi(flat_error)]
pub enum Problem {
    #[error("There is no such file or folder.")]
    Absent,
    #[error("The server does not accept the login.")]
    Login,
    #[error("The server refuses this.")]
    Refused,
    #[error("The server is not reachable: {0}")]
    Unreachable(String),
    #[error("This was cancelled.")]
    Cancelled,
    #[error("The file cannot be written here: {0}")]
    Here(String),
}

impl From<mountli_storage::Error> for Problem {
    fn from(error: mountli_storage::Error) -> Self {
        use mountli_storage::Error;
        match error {
            Error::Absent => Self::Absent,
            Error::Login => Self::Login,
            Error::Refused(_) | Error::Exists | Error::Full => Self::Refused,
            Error::Here(why) => Self::Here(why),
            error @ (Error::Changed | Error::Unreachable(_) | Error::Address(_) | Error::Fingerprint(_)) => {
                Self::Unreachable(error.to_string())
            }
        }
    }
}

impl From<std::io::Error> for Problem {
    fn from(error: std::io::Error) -> Self {
        Self::Here(error.to_string())
    }
}

#[derive(uniffi::Record)]
pub struct Item {
    pub name: String,
    pub folder: bool,
    pub size: u64,
    pub modified: Option<SystemTime>,
}

/// Lets somebody else end a transfer.
#[derive(Default, uniffi::Object)]
pub struct Transfer {
    cancelled: AtomicBool,
    wake: Notify,
}

#[uniffi::export]
impl Transfer {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
        self.wake.notify_one();
    }
}

impl Transfer {
    async fn cancelled(&self) {
        if !self.cancelled.load(Ordering::Acquire) {
            self.wake.notified().await;
        }
    }
}

/// Hears how far a transfer is.
#[uniffi::export(callback_interface)]
pub trait Listener: Send + Sync {
    fn arrived(&self, bytes: u64);
}

#[derive(uniffi::Object)]
pub struct Location {
    storage: Storage,
}

#[uniffi::export]
impl Location {
    #[uniffi::constructor]
    pub fn webdav(address: String, user: String, password: String) -> Result<Arc<Self>, Problem> {
        let target = Target::new(Provider::WebDav, &[("address", &address), ("user", &user)]);
        Ok(Arc::new(Self { storage: Storage::new(&target, &Secrets::password(&password))? }))
    }

    pub fn list(&self, folder: String) -> Result<Vec<Item>, Problem> {
        let entries = RUNTIME.block_on(self.storage.list(&folder))?;
        let item = |entry: mountli_storage::Entry| Item {
            name: entry.name,
            folder: entry.folder,
            size: entry.size,
            modified: entry.modified,
        };
        Ok(entries.into_iter().map(item).collect())
    }

    /// Writes a part of a file into a file on this device, at the same place.
    pub fn save(
        &self,
        file: String,
        start: u64,
        end: u64,
        target: String,
        transfer: Arc<Transfer>,
        listener: Box<dyn Listener>,
    ) -> Result<(), Problem> {
        let mut target = OpenOptions::new().create(true).truncate(false).write(true).open(target)?;
        target.seek(SeekFrom::Start(start))?;
        if start == end {
            return Ok(());
        }
        RUNTIME.block_on(async {
            let mut pieces = tokio::select! {
                pieces = self.storage.stream(&file, start..end, None) => pieces?,
                () = transfer.cancelled() => return Err(Problem::Cancelled),
            };
            let mut missing = end - start;
            loop {
                let piece = tokio::select! {
                    piece = pieces.next() => piece,
                    () = transfer.cancelled() => return Err(Problem::Cancelled),
                };
                let Some(piece) = piece else { break };
                let piece = piece?;
                target.write_all(&piece)?;
                missing = missing.saturating_sub(piece.len() as u64);
                listener.arrived(piece.len() as u64);
            }
            if missing > 0 {
                return Err(Problem::Unreachable("the transfer ended early".to_owned()));
            }
            Ok(())
        })
    }

    pub fn open(&self, file: String, size: u64) -> Arc<OpenFile> {
        Arc::new(OpenFile { reader: Mutex::new(self.storage.open(&file, size, None)) })
    }
}

/// For systems that ask for a file piece by piece.
#[derive(uniffi::Object)]
pub struct OpenFile {
    reader: Mutex<Reader>,
}

#[uniffi::export]
impl OpenFile {
    pub fn read(&self, offset: u64, count: u32) -> Result<Vec<u8>, Problem> {
        let mut reader = self.reader.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(RUNTIME.block_on(reader.read(offset..offset + u64::from(count)))?.to_vec())
    }
}

#[cfg(test)]
mod tests {
    use std::{thread, time::Duration};

    use mountli_testserver::{
        TestServer,
        content::{BIG, BIG_SIZE, ODD, fill},
    };

    use super::*;

    struct Nobody;
    impl Listener for Nobody {
        fn arrived(&self, _: u64) {}
    }

    fn connect(server: &TestServer) -> Arc<Location> {
        Location::webdav(server.address(), String::new(), String::new()).unwrap()
    }

    #[test]
    fn a_part_lands_at_its_own_place() {
        let (server, dir) = (TestServer::local().unwrap(), tempfile::tempdir().unwrap());
        let target = dir.path().join("part");
        let path = target.to_str().unwrap().to_owned();
        connect(&server).save(ODD.to_owned(), 100, 300, path, Transfer::new(), Box::new(Nobody)).unwrap();
        let found = std::fs::read(target).unwrap();
        let mut expected = vec![0; 300];
        fill(ODD, 100, &mut expected[100..]);
        assert_eq!(found, expected);
    }

    #[test]
    fn a_transfer_can_be_cancelled_even_if_the_server_is_silent() {
        let (server, dir) = (TestServer::local().unwrap(), tempfile::tempdir().unwrap());
        let path = dir.path().join("big").to_str().unwrap().to_owned();
        server.control.fall_silent();
        let transfer = Transfer::new();
        let (location, other) = (connect(&server), transfer.clone());
        let work = thread::spawn(move || location.save(BIG.to_owned(), 0, BIG_SIZE, path, other, Box::new(Nobody)));
        thread::sleep(Duration::from_millis(200));
        transfer.cancel();
        assert!(matches!(work.join().unwrap(), Err(Problem::Cancelled)));
    }
}
