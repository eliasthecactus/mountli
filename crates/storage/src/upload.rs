//! A file on its way to the server.

use std::{
    fs::File,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};

use bytes::Bytes;

use crate::{Error, Result, Speed, speed::Brake};

/// Counts the bytes that are on their way. Cheap to clone, and everybody sees the same number.
#[derive(Clone, Debug, Default)]
pub struct Progress {
    sent: Arc<AtomicU64>,
    brake: Arc<Brake>,
}

impl Progress {
    pub fn bytes(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    pub(crate) fn add(&self, bytes: u64) {
        self.sent.fetch_add(bytes, Ordering::Relaxed);
    }

    pub(crate) fn restart(&self) {
        self.sent.store(0, Ordering::Relaxed);
    }

    /// The same count, for somebody who has to keep to a limit.
    pub(crate) fn within(&self, speed: &Speed) -> Self {
        Self { sent: self.sent.clone(), brake: speed.up.clone() }
    }

    /// Waits until this many bytes may leave, see [`Brake::turn`].
    pub(crate) async fn turn(&self, bytes: usize, waiting: impl Fn()) {
        self.brake.turn(bytes, waiting).await;
    }
}

/// The content of a file that nobody changes any more. It stays on the disk while it is sent, and never fills the
/// memory: the system brings in the part that is needed.
#[derive(Clone, Debug)]
pub struct Source {
    content: Bytes,
    pub modified: Option<SystemTime>,
}

impl Source {
    /// The file must stay as it is until this is dropped. Whoever calls this made a copy, or is the only one who writes.
    pub fn file(path: &Path, modified: Option<SystemTime>) -> Result<Self> {
        let here = |error: std::io::Error| Error::Here(error.to_string());
        let file = File::open(path).map_err(here)?;
        // An empty file has nothing to map, and some systems refuse it.
        let empty = file.metadata().map_err(here)?.len() == 0;
        let content = if empty { Bytes::new() } else { Bytes::from_owner(map(&file).map_err(here)?) };
        Ok(Self { content, modified })
    }

    pub fn bytes(content: impl Into<Bytes>) -> Self {
        Self { content: content.into(), modified: None }
    }

    pub fn size(&self) -> u64 {
        self.content.len() as u64
    }

    pub fn content(&self) -> &Bytes {
        &self.content
    }
}

#[allow(unsafe_code)]
fn map(file: &File) -> std::io::Result<memmap2::Mmap> {
    // SAFETY: a mapped file must not become shorter or change. `Source::file` asks for exactly that, and the files it
    // gets are copies in Mountli's own folder that are written once and deleted only after the transfer.
    unsafe { memmap2::Mmap::map(file) }
}
