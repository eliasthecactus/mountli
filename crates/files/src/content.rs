//! The content of one file on this device. It fills up in blocks, in the order in which somebody needs them.

use std::{
    collections::BTreeSet,
    fs::File,
    io,
    ops::Range,
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    time::SystemTime,
};

use bytes::Bytes;
use mountli_storage::{Error, Reader, Result};
use tokio::sync::{Notify, Semaphore};

pub const BLOCK: u64 = 256 * 1024;
/// A program that reads in several places at once, such as a film with sound, gets a request for each of them.
const PLACES: usize = 4;
/// Blocks that are worth waiting for instead of asking for them separately.
const AHEAD: u64 = 8;

pub struct Content {
    /// The number of this content. A new version gets a new number and a new file, so that nobody mixes them up.
    pub store: i64,
    pub path: PathBuf,
    file: File,
    size: AtomicU64,
    parts: Mutex<Parts>,
    arrived: Notify,
    readers: Mutex<Vec<Reader>>,
    places: Semaphore,
}

#[derive(Default)]
struct Parts {
    /// Everything is here. Always so for a file that was changed here.
    whole: bool,
    bits: Vec<u8>,
    loading: BTreeSet<u64>,
    /// Blocks have arrived that the database does not know yet.
    news: bool,
}

impl Parts {
    fn has(&self, block: u64) -> bool {
        self.whole || self.bits.get(block as usize / 8).is_some_and(|byte| byte & (1 << (block % 8)) != 0)
    }
}

/// Lets the others try if this one gives up.
struct Loading<'a> {
    content: &'a Content,
    block: u64,
}

impl Drop for Loading<'_> {
    fn drop(&mut self) {
        self.content.parts().loading.remove(&self.block);
        self.content.arrived.notify_waiters();
    }
}

pub fn blocks(size: u64) -> u64 {
    size.div_ceil(BLOCK)
}

impl Content {
    /// `bits` is what [`Content::news`] said before: nothing for an empty start, and an empty list for a whole file.
    pub fn open(path: PathBuf, store: i64, size: u64, bits: Option<Vec<u8>>) -> io::Result<Self> {
        let fresh = bits.is_none();
        let file = File::options().read(true).write(true).create(fresh).truncate(fresh).open(&path)?;
        let (whole, bits) = match bits {
            Some(bits) if bits.is_empty() => (true, bits),
            bits => (false, bits.unwrap_or_default()),
        };
        if !whole && file.metadata()?.len() != size {
            file.set_len(size)?;
        }
        // Only now, because a size that no disk can hold does not come this far.
        let bits = if fresh { vec![0; blocks(size).div_ceil(8) as usize] } else { bits };
        let parts = Parts { whole: whole || size == 0, bits, ..Parts::default() };
        Ok(Self {
            store,
            path,
            file,
            size: size.into(),
            parts: Mutex::new(parts),
            arrived: Notify::new(),
            readers: Mutex::default(),
            places: Semaphore::new(PLACES),
        })
    }

    fn parts(&self) -> MutexGuard<'_, Parts> {
        self.parts.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn size(&self) -> u64 {
        self.size.load(Ordering::Acquire)
    }

    pub fn whole(&self) -> bool {
        let parts = self.parts();
        parts.whole || (0..blocks(self.size())).all(|block| parts.has(block))
    }

    /// Bytes that are here.
    pub fn here(&self) -> u64 {
        let parts = self.parts();
        if parts.whole {
            return self.size();
        }
        let count = parts.bits.iter().map(|byte| u64::from(byte.count_ones())).sum::<u64>();
        (count * BLOCK).min(self.size())
    }

    /// What the database should know, if that has changed. The blocks are safely on the disk when this returns.
    pub fn news(&self) -> io::Result<Option<(Vec<u8>, u64)>> {
        let bits = {
            let mut parts = self.parts();
            if !std::mem::take(&mut parts.news) {
                return Ok(None);
            }
            parts.bits.clone()
        };
        self.file.sync_data()?;
        let bits = if self.whole() { Vec::new() } else { bits };
        Ok(Some((bits, self.here())))
    }

    /// Reads, and brings in what is missing with readers from `reader`.
    pub async fn read(&self, range: Range<u64>, reader: impl Fn() -> Result<Reader>) -> Result<Bytes> {
        let range = range.start.min(self.size())..range.end.min(self.size());
        let mut found = Vec::with_capacity((range.end - range.start) as usize);
        while range.start + (found.len() as u64) < range.end {
            let at = range.start + found.len() as u64;
            let block = at / BLOCK;
            let end = ((block + 1) * BLOCK).min(range.end);
            match self.fetch(block, &reader).await? {
                // The disk is full, or something like that. The program still gets its bytes.
                Some(bytes) => {
                    let start = (at - block * BLOCK) as usize;
                    let part = bytes.get(start..start + (end - at) as usize);
                    found.extend_from_slice(part.ok_or_else(|| Error::Here("a block is too short".to_owned()))?);
                }
                None => {
                    let start = found.len();
                    found.resize(start + (end - at) as usize, 0);
                    read_at(&self.file, &mut found[start..], at).map_err(here)?;
                }
            }
        }
        Ok(found.into())
    }

    /// Makes sure that a block is here. Returns it only if it could not be stored.
    pub async fn fetch(&self, block: u64, reader: impl Fn() -> Result<Reader>) -> Result<Option<Bytes>> {
        let _loading = loop {
            let arrived = self.arrived.notified();
            tokio::pin!(arrived);
            arrived.as_mut().enable();
            {
                let mut parts = self.parts();
                if parts.has(block) {
                    return Ok(None);
                }
                // Systems ask for the next parts at the same time. They come with the request that is already running.
                let on_its_way = |first: u64| parts.loading.range(first..=block).next().is_some();
                if !on_its_way(block.saturating_sub(AHEAD)) {
                    parts.loading.insert(block);
                    break Loading { content: self, block };
                }
            }
            arrived.await;
        };
        let _place = self.places.acquire().await.map_err(here)?;
        let start = block * BLOCK;
        let mut reader = {
            let mut readers = self.readers.lock().unwrap_or_else(PoisonError::into_inner);
            // One that is already at the right place needs no new request.
            match readers.iter().position(|reader| reader.place() == start) {
                Some(place) => readers.swap_remove(place),
                None if readers.len() >= PLACES => {
                    readers.remove(0);
                    drop(readers);
                    reader()?
                }
                None => {
                    drop(readers);
                    reader()?
                }
            }
        };
        let bytes = reader.read(start..(start + BLOCK).min(self.size())).await?;
        self.readers.lock().unwrap_or_else(PoisonError::into_inner).push(reader);
        if let Err(error) = write_at(&self.file, &bytes, start) {
            tracing::warn!("a part of a file cannot be kept here: {error}");
            return Ok(Some(bytes));
        }
        let mut parts = self.parts();
        parts.bits[block as usize / 8] |= 1 << (block % 8);
        parts.news = true;
        Ok(None)
    }

    /// Ends all requests for this file.
    pub fn rest(&self) {
        self.readers.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }

    /// Only for a file that is whole.
    pub fn write(&self, bytes: &[u8], offset: u64) -> io::Result<()> {
        write_at(&self.file, bytes, offset)?;
        self.size.fetch_max(offset + bytes.len() as u64, Ordering::AcqRel);
        Ok(())
    }

    pub fn set_size(&self, size: u64) -> io::Result<()> {
        self.file.set_len(size)?;
        self.size.store(size, Ordering::Release);
        self.parts().whole = true;
        Ok(())
    }

    /// From now on, this is a file that belongs to this device.
    pub fn own(&self) {
        let mut parts = self.parts();
        parts.whole = true;
        parts.news = false;
    }

    pub fn save(&self) -> io::Result<()> {
        self.file.sync_data()
    }

    pub fn set_modified(&self, time: SystemTime) -> io::Result<()> {
        self.file.set_modified(time)
    }

    /// Another file with the same content. Many disks do this without copying anything.
    pub fn copy(&self, path: &Path) -> io::Result<()> {
        std::fs::copy(&self.path, path)?;
        Ok(())
    }
}

pub fn here(error: impl ToString) -> Error {
    Error::Here(error.to_string())
}

#[cfg(unix)]
fn read_at(file: &File, bytes: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, bytes, offset)
}

#[cfg(unix)]
fn write_at(file: &File, bytes: &[u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, offset)
}

#[cfg(windows)]
fn read_at(file: &File, mut bytes: &mut [u8], mut offset: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        let count = std::os::windows::fs::FileExt::seek_read(file, bytes, offset)?;
        if count == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        (bytes, offset) = (&mut bytes[count..], offset + count as u64);
    }
    Ok(())
}

#[cfg(windows)]
fn write_at(file: &File, mut bytes: &[u8], mut offset: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        let count = std::os::windows::fs::FileExt::seek_write(file, bytes, offset)?;
        (bytes, offset) = (&bytes[count..], offset + count as u64);
    }
    Ok(())
}
