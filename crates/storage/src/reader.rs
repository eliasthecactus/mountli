//! Reading a file the way programs do: a bit here, then a jump, then a long run.

use std::ops::Range;

use bytes::{Bytes, BytesMut};
use futures_util::StreamExt;

use crate::{Error, Mark, Pieces, Result, Storage};

/// The first request after a jump. A program that only looks at the end of a film costs no more than this.
const FIRST: u64 = 1 << 20;
/// Each request of a long run is twice as long as the one before, up to this. The data still arrives in small pieces.
const LONGEST: u64 = 256 << 20;

/// An open file. Nothing is fetched before it is needed, and nothing is kept after it was read.
pub struct Reader {
    storage: Storage,
    file: String,
    size: u64,
    /// All parts have to come from the same version.
    mark: Option<Mark>,
    /// The place in the file that comes next.
    at: u64,
    /// The end of the current request.
    end: u64,
    length: u64,
    pieces: Option<Pieces>,
    rest: Bytes,
}

impl Reader {
    pub(crate) fn new(storage: Storage, file: String, size: u64, mark: Option<Mark>) -> Self {
        Self { storage, file, size, mark, at: 0, end: 0, length: FIRST, pieces: None, rest: Bytes::new() }
    }

    /// The place that can be read without a new request.
    pub fn place(&self) -> u64 {
        self.at
    }

    /// Exactly the bytes in `range`, or fewer at the end of the file.
    pub async fn read(&mut self, range: Range<u64>) -> Result<Bytes> {
        let range = range.start.min(self.size)..range.end.min(self.size);
        self.storage.rested()?;
        let mut answer = self.run(range.clone()).await;
        if matches!(answer, Err(Error::Unreachable(_))) {
            self.stop();
            answer = self.run(range).await;
        }
        if answer.is_err() {
            self.stop();
        }
        self.storage.remember(answer)
    }

    fn stop(&mut self) {
        self.pieces = None;
        self.rest = Bytes::new();
        self.end = self.at;
        self.length = FIRST;
    }

    async fn run(&mut self, range: Range<u64>) -> Result<Bytes> {
        if range.start != self.at {
            self.stop();
            self.at = range.start;
            self.end = range.start;
        }
        let mut found = BytesMut::new();
        while self.at < range.end {
            if self.rest.is_empty() {
                self.rest = self.next(range.end).await?;
            }
            let count = (range.end - self.at).min(self.rest.len() as u64);
            let part = self.rest.split_to(count as usize);
            self.at += count;
            if found.is_empty() && self.at == range.end {
                return Ok(part);
            }
            found.extend_from_slice(&part);
        }
        Ok(found.freeze())
    }

    async fn next(&mut self, needed: u64) -> Result<Bytes> {
        if self.at == self.end {
            self.end = (self.at + self.length).max(needed).min(self.size);
            self.length = (self.length * 2).min(LONGEST);
            let part = self.storage.part(&self.file, self.at..self.end, self.mark.as_ref(), Some(self.size));
            self.pieces = Some(part.await?);
        }
        let ended = || Error::Unreachable("the transfer ended early".to_owned());
        match self.pieces.as_mut().ok_or_else(ended)?.next().await {
            Some(piece) => piece,
            None => Err(ended()),
        }
    }
}
