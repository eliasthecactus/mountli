//! A file on its way to the server.

use std::{
    fs::File,
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};

use bytes::Bytes;

use crate::{Error, Result, Speed, beside, speed::Brake};

/// Up to this size, a file in another form is made in the memory.
const SMALL: u64 = 1 << 20;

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

    /// The server did not keep this much, and gets it again.
    pub(crate) fn take_back(&self, bytes: u64) {
        self.sent.fetch_sub(bytes.min(self.bytes()), Ordering::Relaxed);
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
    /// Where it is on the disk.
    path: Option<PathBuf>,
}

impl Source {
    /// The file must stay as it is until this is dropped. Whoever calls this made a copy, or is the only one who writes.
    pub fn file(path: &Path, modified: Option<SystemTime>) -> Result<Self> {
        let here = |error: std::io::Error| Error::Here(error.to_string());
        let file = File::open(path).map_err(here)?;
        // An empty file has nothing to map, and some systems refuse it.
        let empty = file.metadata().map_err(here)?.len() == 0;
        let content = if empty { Bytes::new() } else { Bytes::from_owner(map(&file).map_err(here)?) };
        Ok(Self { content, modified, path: Some(path.to_owned()) })
    }

    pub fn bytes(content: impl Into<Bytes>) -> Self {
        Self { content: content.into(), modified: None, path: None }
    }

    pub fn size(&self) -> u64 {
        self.content.len() as u64
    }

    pub fn content(&self) -> &Bytes {
        &self.content
    }

    /// The same file in another form, for example encrypted. If it is not small, it waits on the disk next to this one,
    /// until nobody needs it any more.
    pub(crate) fn rewritten(
        &self,
        size: u64,
        fill: impl FnOnce(&[u8], &mut dyn FnMut(&[u8]) -> Result<()>) -> Result<()>,
    ) -> Result<Self> {
        let Some(path) = self.path.as_ref().filter(|_| size > SMALL) else {
            let mut content = Vec::with_capacity(size as usize);
            fill(&self.content, &mut |part| {
                content.extend_from_slice(part);
                Ok(())
            })?;
            return Ok(Self { content: content.into(), modified: self.modified, path: None });
        };
        let here = |error: std::io::Error| Error::Here(error.to_string());
        let mut new = Waiting { path: path.with_file_name(&beside("")[1..]), map: None };
        let mut file = File::options().read(true).write(true).create_new(true).open(&new.path).map_err(here)?;
        fill(&self.content, &mut |part| file.write_all(part).map_err(here))?;
        new.map = Some(map(&file).map_err(here)?);
        Ok(Self { content: Bytes::from_owner(new), modified: self.modified, path: None })
    }
}

/// A file that disappears together with its last reader.
struct Waiting {
    map: Option<memmap2::Mmap>,
    path: PathBuf,
}

impl AsRef<[u8]> for Waiting {
    fn as_ref(&self) -> &[u8] {
        self.map.as_deref().unwrap_or_default()
    }
}

impl Drop for Waiting {
    fn drop(&mut self) {
        // Some systems do not delete a file that is in use.
        self.map = None;
        let _ = std::fs::remove_file(&self.path);
    }
}

#[allow(unsafe_code)]
fn map(file: &File) -> std::io::Result<memmap2::Mmap> {
    // SAFETY: a mapped file must not become shorter or change. `Source::file` asks for exactly that, and the files it
    // gets are copies in Mountli's own folder that are written once and deleted only after the transfer.
    unsafe { memmap2::Mmap::map(file) }
}
