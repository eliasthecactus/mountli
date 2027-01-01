//! Files that consist of a header and of pieces, each encrypted and checked for itself. Both formats for encrypted
//! folders are like this. They only differ in the sizes, and in how a piece is opened.

use std::{
    collections::VecDeque,
    ops::Range,
    sync::{Arc, Mutex, PoisonError},
};

use bytes::{Bytes, BytesMut};
use futures_util::{StreamExt, stream};
use zeroize::Zeroizing;

use crate::{Error, Mark, Pieces, Result, Storage, Version};

/// Keys of files that are being read.
const KEYS: usize = 16;
/// What a storage says whose transfer just stops. Only a look tells whether the file ends there.
const ENDED: &str = "the transfer ended early";

pub fn random<const SIZE: usize>() -> Result<Zeroizing<[u8; SIZE]>> {
    let mut bytes = Zeroizing::new([0; SIZE]);
    getrandom::fill(&mut *bytes).map_err(|error| Error::Here(error.to_string()))?;
    Ok(bytes)
}

/// For work that would keep others waiting.
pub async fn apart<T: Send + 'static>(work: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(work).await.map_err(|error| Error::Here(error.to_string()))?
}

/// The folder around it and its name. `None` for the top.
pub fn split(path: &str) -> Option<(&str, &str)> {
    path.trim_end_matches('/').rsplit_once('/')
}

/// How big everything is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub header: u64,
    /// The plain size of every piece but the last.
    pub piece: u64,
    /// How much longer a piece is on the server.
    pub extra: u64,
}

impl Shape {
    /// The size of a whole piece on the server.
    pub fn whole(self) -> u64 {
        self.piece + self.extra
    }

    /// The size of a file, from its size on the server. `None` if no file has such a size.
    pub fn plain(self, size: u64) -> Option<u64> {
        let content = size.checked_sub(self.header)?;
        let (whole, rest) = (content / self.whole(), content % self.whole());
        let rest = if rest == 0 { 0 } else { rest.checked_sub(self.extra).filter(|rest| *rest > 0)? };
        Some(whole * self.piece + rest)
    }

    /// The size that is shown. Something that cannot be a file must not look like an empty one.
    pub fn shown(self, size: u64) -> u64 {
        self.plain(size).unwrap_or(size.max(1))
    }

    /// The size on the server of a file with this size.
    pub fn sealed(self, size: u64) -> u64 {
        let rest = size % self.piece;
        let rest = if rest == 0 { 0 } else { rest + self.extra };
        self.header + size / self.piece * self.whole() + rest
    }

    /// Where these pieces are on the server, in a file with this size.
    fn range(self, pieces: Range<u64>, size: u64) -> Range<u64> {
        let start = self.header + pieces.start * self.whole();
        start..(self.header + pieces.end * self.whole()).min(self.sealed(size))
    }
}

pub trait Format: Sync {
    /// What opens the pieces of one single file.
    type Key: Send + Sync + 'static;

    fn shape(&self) -> Shape;

    fn key(&self, header: &[u8]) -> Result<Self::Key>;

    /// The plain content of one piece, or an error if anything in it is not as it was written.
    fn open(key: &Self::Key, number: u64, piece: BytesMut) -> Result<Bytes>;
}

type Keys<F> = Arc<Mutex<VecDeque<(String, Mark, Arc<<F as Format>::Key>)>>>;

/// Reads the files of a storage. All paths are the ones on the server.
pub struct Contents<F: Format> {
    inner: Storage,
    keys: Keys<F>,
}

impl<F: Format + 'static> Contents<F> {
    pub fn new(inner: Storage) -> Self {
        Self { inner, keys: Arc::default() }
    }

    pub fn forget(&self, file: &str) {
        forget::<F>(&self.keys, file);
    }

    /// The size saves a question, if somebody knows it.
    pub async fn read(
        &self,
        format: &F,
        file: &str,
        mut range: Range<u64>,
        mark: Option<&Mark>,
        size: Option<u64>,
    ) -> Result<Pieces> {
        let shape = format.shape();
        let (mut mark, mut size) = (mark.cloned(), size);
        // Both the end of the last piece and the version for more than one question have to be known.
        if (size.is_none() && !range.end.is_multiple_of(shape.piece)) || (mark.is_none() && range.start >= shape.piece)
        {
            let about = self.inner.look(file, false).await?;
            size = Some(shape.plain(about.size).ok_or(Error::Damaged)?);
            mark = mark.or(about.mark);
        }
        range.end = range.end.min(size.unwrap_or(range.end));
        if range.is_empty() {
            return Ok(stream::empty().boxed());
        }
        let expected = size.map(|size| shape.sealed(size));
        let flow = match self.start(format, file, range, mark.as_ref(), size).await {
            Ok(flow) => flow,
            Err(error) => return Err(why(&self.inner, file, mark.as_ref(), expected, error).await),
        };
        let (inner, keys) = (self.inner.clone(), self.keys.clone());
        // If a piece is not valid, a look tells whether the file is damaged or only another one.
        let start = (flow, inner, keys, file.to_owned(), mark);
        let plain = stream::try_unfold(start, move |(mut flow, inner, keys, file, mark)| async move {
            match flow.next().await {
                Ok(Some(piece)) => Ok(Some((piece, (flow, inner, keys, file, mark)))),
                Ok(None) => Ok(None),
                Err(error) => {
                    drop(flow);
                    // Two versions can have the same mark, if a server only knows the second of a change.
                    forget::<F>(&keys, &file);
                    Err(why(&inner, &file, mark.as_ref(), expected, error).await)
                }
            }
        });
        Ok(plain.boxed())
    }

    async fn start(
        &self,
        format: &F,
        file: &str,
        range: Range<u64>,
        mark: Option<&Mark>,
        size: Option<u64>,
    ) -> Result<Flow<F>> {
        let shape = format.shape();
        let pieces = range.start / shape.piece..range.end.div_ceil(shape.piece);
        let mut sealed = shape.range(pieces.clone(), size.unwrap_or(range.end));
        let mut key = mark.and_then(|mark| {
            let keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
            keys.iter().find(|(known, version, _)| *known == file && version == mark).map(|(_, _, key)| key.clone())
        });
        if key.is_none() && pieces.start == 0 {
            sealed.start = 0;
        } else if key.is_none() {
            let mut header = BytesMut::new();
            let mut pieces = self.inner.stream(file, 0..shape.header, mark).await?;
            while let Some(piece) = pieces.next().await {
                header.extend_from_slice(&piece?);
            }
            if (header.len() as u64) < shape.header {
                return Err(ended());
            }
            key = Some(self.keep(format, file, mark, &header)?);
        }
        let mut flow = Flow {
            pieces: Some(self.inner.stream(file, sealed.clone(), mark).await?),
            missing: sealed.end - sealed.start,
            waiting: BytesMut::new(),
            number: pieces.start,
            skip: (range.start % shape.piece) as usize,
            count: range.end - range.start,
            whole: shape.whole(),
            key,
        };
        if flow.key.is_none() {
            let header = flow.take(shape.header).await?;
            flow.key = Some(self.keep(format, file, mark, &header)?);
        }
        Ok(flow)
    }

    fn keep(&self, format: &F, file: &str, mark: Option<&Mark>, header: &[u8]) -> Result<Arc<F::Key>> {
        let key = Arc::new(format.key(header)?);
        if let Some(mark) = mark {
            let mut keys = self.keys.lock().unwrap_or_else(PoisonError::into_inner);
            keys.truncate(KEYS - 1);
            keys.push_front((file.to_owned(), mark.clone(), key.clone()));
        }
        Ok(key)
    }

    /// Earlier versions, with the size that a person knows.
    pub async fn versions(&self, format: &F, file: &str) -> Result<Vec<Version>> {
        let found = self.inner.versions(file).await?;
        // No encrypted file has just any size. Something else was there once.
        let plain = |version: Version| Some(Version { size: format.shape().plain(version.size)?, ..version });
        Ok(found.into_iter().filter_map(plain).collect())
    }

    pub async fn version(&self, format: &F, file: &str, version: &Version) -> Result<Pieces> {
        let shape = format.shape();
        let sealed = Version { size: shape.sealed(version.size), ..version.clone() };
        let mut flow = Flow::<F> {
            pieces: Some(self.inner.version(file, &sealed).await?),
            missing: sealed.size,
            waiting: BytesMut::new(),
            key: None,
            number: 0,
            whole: shape.whole(),
            skip: 0,
            count: version.size,
        };
        // Every version has a key of its own.
        let header = flow.take(shape.header).await?;
        flow.key = Some(Arc::new(format.key(&header)?));
        let next = |mut flow: Flow<F>| async move { Ok(flow.next().await?.map(|piece| (piece, flow))) };
        Ok(stream::try_unfold(flow, next).boxed())
    }
}

fn forget<F: Format>(keys: &Keys<F>, file: &str) {
    keys.lock().unwrap_or_else(PoisonError::into_inner).retain(|(known, _, _)| known != file);
}

fn ended() -> Error {
    Error::Unreachable(ENDED.to_owned())
}

/// Something is not as expected: the file is damaged, or only another one than a moment ago, or the rest of it did not
/// arrive. Runs when nothing else of this file is on its way, because that may use the only connection.
async fn why(inner: &Storage, file: &str, mark: Option<&Mark>, size: Option<u64>, error: Error) -> Error {
    if !matches!(error, Error::Damaged | Error::Changed) && error != ended() {
        return error;
    }
    match inner.look(file, false).await {
        Ok(about) if mark.is_some_and(|mark| !about.mark.as_ref().is_some_and(|now| now.same(mark))) => Error::Changed,
        Ok(about) if size.is_some_and(|size| size != about.size) => Error::Damaged,
        Ok(_) => error,
        Err(error) => error,
    }
}

/// A part of a file on its way from the server.
struct Flow<F: Format> {
    pieces: Option<Pieces>,
    /// How much is still to come from the server.
    missing: u64,
    waiting: BytesMut,
    key: Option<Arc<F::Key>>,
    number: u64,
    /// The size of a whole piece on the server.
    whole: u64,
    /// What nobody asked for at the start, and how much was asked for after that.
    skip: usize,
    count: u64,
}

impl<F: Format> Flow<F> {
    async fn take(&mut self, count: u64) -> Result<BytesMut> {
        while (self.waiting.len() as u64) < count {
            let piece = self.pieces.as_mut().ok_or(Error::Damaged)?.next().await.ok_or_else(ended)??;
            self.missing = self.missing.saturating_sub(piece.len() as u64);
            self.waiting.extend_from_slice(&piece);
        }
        Ok(self.waiting.split_to(count as usize))
    }

    async fn next(&mut self) -> Result<Option<Bytes>> {
        while self.count > 0 {
            let size = self.whole.min(self.waiting.len() as u64 + self.missing);
            let piece = self.take(size).await?;
            let mut plain = F::open(self.key.as_ref().ok_or(Error::Damaged)?, self.number, piece)?;
            self.number += 1;
            let _ = plain.split_to(std::mem::take(&mut self.skip).min(plain.len()));
            plain.truncate(self.count.min(plain.len() as u64) as usize);
            self.count -= plain.len() as u64;
            if !plain.is_empty() {
                return Ok(Some(plain));
            }
            if self.missing == 0 && self.waiting.is_empty() {
                return Err(Error::Damaged);
            }
        }
        // The storage below may want to hear that this is the end.
        if let Some(mut pieces) = self.pieces.take() {
            let _ = pieces.next().await;
        }
        Ok(None)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use futures_util::TryStreamExt;

    use super::*;

    /// Every piece is one byte longer, and that byte has to be right.
    struct Simple;

    impl Format for Simple {
        type Key = ();

        fn shape(&self) -> Shape {
            Shape { header: 2, piece: 4, extra: 1 }
        }

        fn key(&self, header: &[u8]) -> Result<()> {
            if header == b"ok" { Ok(()) } else { Err(Error::Damaged) }
        }

        fn open((): &(), _: u64, mut piece: BytesMut) -> Result<Bytes> {
            if piece.split_to(1) == "+" { Ok(piece.freeze()) } else { Err(Error::Damaged) }
        }
    }

    /// Reads 10 bytes from the third on, from a server that sends this after the header.
    async fn read(sent: &'static str) -> Result<Vec<u8>> {
        let pieces = sent.as_bytes().chunks(3).map(|part| Ok(Bytes::from_static(part)));
        let flow = Flow::<Simple> {
            pieces: Some(stream::iter(pieces.collect::<Vec<_>>()).boxed()),
            missing: 15,
            waiting: BytesMut::new(),
            key: Some(Arc::new(())),
            number: 0,
            whole: 5,
            skip: 2,
            count: 10,
        };
        let next = |mut flow: Flow<Simple>| async move { Result::Ok(flow.next().await?.map(|piece| (piece, flow))) };
        Ok(stream::try_unfold(flow, next).try_collect::<Vec<_>>().await?.concat())
    }

    #[tokio::test]
    async fn a_transfer_that_just_stops_is_no_end() {
        let all = "+abcd+efgh+ijkl";
        assert_eq!(read(all).await.unwrap(), b"cdefghijkl");
        // Also exactly between two pieces, where everything that has arrived is valid.
        for end in 0..all.len() {
            assert_eq!(read(&all[..end]).await, Err(ended()), "{end}");
        }
        assert_eq!(read("+abcd-efgh+ijkl").await, Err(Error::Damaged));
    }

    #[test]
    fn only_some_sizes_belong_to_a_file() {
        let shape = Simple.shape();
        for size in 0..40 {
            assert_eq!(shape.plain(shape.sealed(size)), Some(size));
        }
        for size in [0, 1, 3, 8, 13] {
            assert_eq!((shape.plain(size), shape.shown(size)), (None, size.max(1)));
        }
    }
}
