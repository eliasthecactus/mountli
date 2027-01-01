//! The answers to Windows. It asks on several threads of its own, and each of them may wait for the server.

use std::{
    io::ErrorKind,
    ops::Range,
    path::{Path, PathBuf},
    process,
    sync::mpsc::Sender,
    time::{Duration, Instant},
};

use cloud_filter::{
    error::{CResult, CloudErrorKind},
    filter::{Request, StateWatchEvent, SyncFilter, info, ticket},
    utility::WriteAt,
};
use mountli_files::{Files, State};
use mountli_storage::Error;
use tokio::runtime::Handle;

use crate::{
    Shared,
    disk::{self, Note},
    keeper::Event,
};

/// Windows takes content only in multiples of this.
const PAGE: u64 = 4096;
/// Content is handed over in pieces. Windows often refuses smaller ones, with a different error each time. Bigger ones
/// take less work, but after a minute without any, Windows gives up. So they only grow while they arrive quickly.
const SMALLEST: usize = 1 << 20;
const BIGGEST: usize = 4 << 20;
const QUICK: Duration = Duration::from_millis(200);
const SLOW: Duration = Duration::from_secs(2);
/// Before Windows itself gives up after a minute.
const PATIENCE: Duration = Duration::from_secs(50);
/// Entries for which Windows gets its answer at once.
const BATCH: usize = 256;

pub struct Filter {
    pub files: Files,
    pub runtime: Handle,
    pub shared: Shared,
    pub events: Sender<Event>,
}

/// What is still to be handed over.
struct Pieces<'a> {
    ticket: &'a ticket::FetchData,
    size: u64,
    at: u64,
    bytes: Vec<u8>,
    piece: usize,
    last: Instant,
}

impl Pieces<'_> {
    fn take(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.bytes.extend_from_slice(bytes);
        // What is left over has to be big enough as well.
        while self.bytes.len() >= self.piece + SMALLEST {
            self.send(self.piece)?;
        }
        Ok(())
    }

    fn end(mut self) -> Result<(), Error> {
        if self.bytes.is_empty() { Ok(()) } else { self.send(self.bytes.len()) }
    }

    fn send(&mut self, count: usize) -> Result<(), Error> {
        self.ticket.write_at(&self.bytes[..count], self.at).map_err(|error| {
            // This is also how Windows says that the program is gone.
            tracing::debug!("Windows does not take a part of a file: {error}");
            Error::Here("the program does not wait any more".to_owned())
        })?;
        self.bytes.drain(..count);
        self.at += count as u64;
        // For the sign in Explorer. Nothing depends on it.
        let _ = self.ticket.report_progress(self.size, self.at);
        match self.last.elapsed() {
            took if took < QUICK => self.piece = (self.piece * 2).min(BIGGEST),
            took if took > SLOW => self.piece = (self.piece / 2).max(SMALLEST),
            _ => {}
        }
        self.last = Instant::now();
        Ok(())
    }
}

impl Filter {
    fn send(&self, note: &Note, size: u64, ticket: &ticket::FetchData, wanted: Range<u64>) -> Result<(), Error> {
        let start = wanted.start / PAGE * PAGE;
        let end = wanted.end.next_multiple_of(PAGE).min(size);
        let (bytes, piece) = (Vec::with_capacity(BIGGEST + 2 * SMALLEST), SMALLEST);
        let mut pieces = Pieces { ticket, size, at: start, bytes, piece, last: Instant::now() };
        let work = self.files.hand_out(note.id, note.edition, start..end, |bytes| pieces.take(bytes));
        self.runtime.block_on(work)?;
        pieces.end()
    }

    fn tell(&self, paths: impl IntoIterator<Item = PathBuf>) {
        let paths: Vec<_> = paths.into_iter().filter_map(|path| self.shared.inside(&path)).collect();
        if !paths.is_empty() {
            let _ = self.events.send(Event::Look(paths));
        }
    }

    /// Whether Mountli has the content of a file as it is now.
    fn is_unchanged(&self, path: &Path) -> bool {
        let path = self.shared.inside(path).map(|path| self.shared.at(&path));
        let Some(found) = path.and_then(|path| disk::look(&path).ok().flatten()) else { return false };
        let Some(note) = &found.note else { return false };
        let seen = self.shared.index().get(note.id).map(|seen| seen.note.clone());
        seen.is_some_and(|base| !found.changed(&base))
    }

    /// Whether a program may delete or move something. Mountli itself always may.
    fn may_change(&self, request: &Request) -> bool {
        !self.files.read_only() || is_mine(request)
    }
}

fn is_mine(request: &Request) -> bool {
    request.process().is_some_and(|program| program.id() == process::id())
}

fn done(answer: windows::core::Result<()>) -> CResult<()> {
    answer.map_err(|error| {
        tracing::debug!("Windows does not take an answer: {error}");
        CloudErrorKind::Unsuccessful
    })
}

impl SyncFilter for Filter {
    fn fetch_data(&self, request: Request, ticket: ticket::FetchData, info: info::FetchData) -> CResult<()> {
        let note = Note::read(request.file_blob()).ok_or(CloudErrorKind::InvalidRequest)?;
        self.send(&note, request.file_size(), &ticket, info.required_file_range()).map_err(|error| {
            if matches!(error, Error::Changed | Error::Absent) {
                // The entry in the folder is out of date.
                self.tell([request.path()]);
            }
            refuse(&error)
        })
    }

    fn fetch_placeholders(
        &self,
        request: Request,
        ticket: ticket::FetchPlaceholders,
        _: info::FetchPlaceholders,
    ) -> CResult<()> {
        let folder = if request.file_id() == request.sync_root_file_id() {
            Files::ROOT
        } else {
            Note::read(request.file_blob()).ok_or(CloudErrorKind::InvalidRequest)?.id
        };
        let list = async { tokio::time::timeout(PATIENCE, self.files.list(folder)).await };
        let late = || Error::Unreachable("it does not answer".to_owned());
        let items = self.runtime.block_on(list).map_err(|_| late()).flatten().map_err(|error| refuse(&error))?;
        let (possible, hidden): (Vec<_>, Vec<_>) =
            items.iter().filter(|item| item.state != State::Here).partition(|item| disk::possible(&item.name));
        if !hidden.is_empty() {
            tracing::warn!("{} names cannot be shown on Windows", hidden.len());
        }
        let mut entries: Vec<_> = possible.iter().map(|item| disk::placeholder(item, self.files.read_only())).collect();
        let mut missing = 0;
        for (items, batch) in possible.chunks(BATCH).zip(entries.chunks_mut(BATCH)) {
            let _ = ticket.pass_with_placeholders(batch);
            for (item, entry) in items.iter().zip(batch) {
                match entry.result() {
                    // What is not really there must not look as if somebody had deleted it.
                    Ok(_) => self.shared.index().set(Note::of(item), item.folder),
                    // It is there already, if this was interrupted the last time.
                    Err(error) if disk::plain(error.clone()).kind() == ErrorKind::AlreadyExists => {}
                    Err(error) => {
                        missing += 1;
                        tracing::debug!("Windows does not take an entry of a folder: {error}");
                    }
                }
            }
        }
        if missing == possible.len() && missing > 0 {
            return Err(CloudErrorKind::Unsuccessful);
        }
        let _ = self.events.send(Event::Listed(folder));
        Ok(())
    }

    fn closed(&self, request: Request, _: info::Closed) {
        if !is_mine(&request) {
            self.tell([request.path()]);
        }
    }

    fn dehydrate(&self, request: Request, ticket: ticket::Dehydrate, _: info::Dehydrate) -> CResult<()> {
        // Windows only asks this for a file that is in sync. But it does not notice every change, and then nobody else
        // has the content yet.
        if is_mine(&request) || self.is_unchanged(&request.path()) {
            return done(ticket.pass());
        }
        self.tell([request.path()]);
        Err(CloudErrorKind::NotInSync)
    }

    fn delete(&self, request: Request, ticket: ticket::Delete, _: info::Delete) -> CResult<()> {
        if self.may_change(&request) { done(ticket.pass()) } else { Err(CloudErrorKind::AccessDenied) }
    }

    fn deleted(&self, request: Request, _: info::Deleted) {
        self.tell([request.path()]);
    }

    fn rename(&self, request: Request, ticket: ticket::Rename, _: info::Rename) -> CResult<()> {
        if self.may_change(&request) { done(ticket.pass()) } else { Err(CloudErrorKind::AccessDenied) }
    }

    fn renamed(&self, request: Request, info: info::Renamed) {
        self.tell([info.source_path(), request.path()]);
    }

    fn state_changed(&self, event: StateWatchEvent) {
        match event {
            StateWatchEvent::Changed(paths) => self.tell(paths),
            StateWatchEvent::Stopped(error) => {
                tracing::error!("Windows does not say any more what changes in the folder: {error}");
                let _ = self.events.send(Event::Blind);
            }
        }
    }
}

fn refuse(error: &Error) -> CloudErrorKind {
    let (reason, kind) = match error {
        Error::Absent => ("it is not there", CloudErrorKind::NotInSync),
        Error::Changed => ("there is a newer version", CloudErrorKind::NotInSync),
        Error::Login => ("the login is not accepted", CloudErrorKind::AuthenticationFailed),
        Error::Password | Error::NoVault { .. } | Error::Vault(_) => {
            ("the encrypted folder cannot be opened", CloudErrorKind::AuthenticationFailed)
        }
        Error::Damaged => ("the encrypted content is damaged", CloudErrorKind::Unsuccessful),
        Error::Refused(_) | Error::Locked(_) => ("the server refuses", CloudErrorKind::AccessDenied),
        Error::Unreachable(_) | Error::Address(_) => {
            ("the server is not reachable", CloudErrorKind::NetworkUnavailable)
        }
        Error::Here(_) => ("nobody waits for it", CloudErrorKind::RequestAborted),
        _ => ("something else is wrong", CloudErrorKind::Unsuccessful),
    };
    tracing::warn!("something cannot be read: {reason}");
    kind
}

/// The path from the top of the folder. Windows writes the same folder with capital or small letters, as it likes.
pub fn inside(root: &Path, path: &Path) -> Option<PathBuf> {
    let mut parts = path.components();
    for expected in root.components() {
        let found = parts.next()?;
        if found.as_os_str().to_string_lossy().to_lowercase() != expected.as_os_str().to_string_lossy().to_lowercase() {
            return None;
        }
    }
    Some(parts.as_path().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_is_found_in_the_folder() {
        let root = Path::new(r"C:\Users\Anna\Mountli");
        assert_eq!(inside(root, Path::new(r"c:\users\anna\mountli\A\b.txt")).unwrap(), Path::new(r"A\b.txt"));
        assert_eq!(inside(root, root).unwrap(), Path::new(""));
        assert_eq!(inside(root, Path::new(r"C:\Users\Anna\Other\b.txt")), None);
    }
}
