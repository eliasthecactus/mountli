//! The answers to Windows. It asks on several threads of its own, and each of them may wait for the server.

use std::{
    ops::Range,
    time::{Duration, Instant},
};

use cloud_filter::{
    error::{CResult, CloudErrorKind},
    filter::{Request, SyncFilter, info, ticket},
    metadata::Metadata,
    placeholder_create_info::PlaceholderCreateInfo,
    utility::{FileTime, WriteAt},
};
use mountli_storage::{Entry, Error, Storage};
use tokio::runtime::Handle;

/// Windows takes content only in multiples of this.
const PAGE: u64 = 4096;
/// Content is handed over in pieces. Windows often refuses smaller ones, with a different error each time. Bigger ones
/// take less work, but after a minute without any, Windows gives up. So they only grow while they arrive quickly.
const SMALLEST: u64 = 1 << 20;
const BIGGEST: u64 = 4 << 20;
const QUICK: Duration = Duration::from_millis(200);
const SLOW: Duration = Duration::from_secs(2);
/// Windows itself refuses more than 4 KiB of notes for each entry.
const LONGEST_PATH: usize = 4096;
/// Entries for which Windows gets its answer at once.
const BATCH: usize = 256;
const READ_ONLY: u32 = 0x1;

pub struct Files {
    storage: Storage,
    runtime: Handle,
}

impl Files {
    pub fn new(storage: Storage, runtime: Handle) -> Self {
        Self { storage, runtime }
    }

    fn send(&self, path: &str, size: u64, ticket: &ticket::FetchData, wanted: Range<u64>) -> CResult<()> {
        let mut reader = self.storage.open(path, size, None);
        let mut at = wanted.start / PAGE * PAGE;
        let end = wanted.end.next_multiple_of(PAGE).min(size);
        let mut piece = SMALLEST;
        while at < end {
            let start = Instant::now();
            // Without a small rest at the end.
            let next = if end - at < piece + SMALLEST { end } else { at + piece };
            let bytes = self.runtime.block_on(reader.read(at..next)).map_err(|error| refuse(&error))?;
            if bytes.len() as u64 != next - at {
                tracing::warn!("a part of a file has the wrong length");
                return Err(CloudErrorKind::Unsuccessful);
            }
            if let Err(error) = ticket.write_at(&bytes, at) {
                // This is also how Windows says that the program is gone.
                tracing::debug!("Windows does not take a part of a file: {error}");
                return Err(CloudErrorKind::RequestAborted);
            }
            at = next;
            // For the sign in Explorer. Nothing depends on it.
            let _ = ticket.report_progress(size, at);
            match start.elapsed() {
                took if took < QUICK => piece = (piece * 2).min(BIGGEST),
                took if took > SLOW => piece = (piece / 2).max(SMALLEST),
                _ => {}
            }
        }
        Ok(())
    }
}

impl SyncFilter for Files {
    fn fetch_data(&self, request: Request, ticket: ticket::FetchData, info: info::FetchData) -> CResult<()> {
        let path = path(&request)?;
        self.send(&path, request.file_size(), &ticket, info.required_file_range())
    }

    fn fetch_placeholders(
        &self,
        request: Request,
        ticket: ticket::FetchPlaceholders,
        _: info::FetchPlaceholders,
    ) -> CResult<()> {
        let folder = path(&request)?;
        let entries = self.runtime.block_on(self.storage.list(&folder)).map_err(|error| refuse(&error))?;
        let all = entries.len();
        let mut placeholders: Vec<_> = entries.iter().filter_map(|entry| placeholder(&folder, entry)).collect();
        if placeholders.len() < all {
            tracing::warn!("{} names cannot be shown on Windows", all - placeholders.len());
        }
        for batch in placeholders.chunks_mut(BATCH) {
            ticket.pass_with_placeholders(batch).map_err(|error| {
                tracing::warn!("Windows does not take the entries of a folder: {error}");
                CloudErrorKind::Unsuccessful
            })?;
        }
        Ok(())
    }
}

/// The path on the server. Windows keeps it for us with every entry.
fn path(request: &Request) -> CResult<String> {
    if request.file_id() == request.sync_root_file_id() {
        return Ok("/".to_owned());
    }
    match std::str::from_utf8(request.file_blob()) {
        Ok(path) if path.starts_with('/') => Ok(path.to_owned()),
        _ => Err(CloudErrorKind::InvalidRequest),
    }
}

/// `None` if Windows cannot have a file with this name.
fn placeholder(folder: &str, entry: &Entry) -> Option<PlaceholderCreateInfo> {
    let path = format!("{}/{}", folder.trim_end_matches('/'), entry.name);
    if !possible(&entry.name) || path.len() > LONGEST_PATH {
        return None;
    }
    let about = if entry.folder { Metadata::directory() } else { Metadata::file().size(entry.size) };
    let about = match entry.modified.and_then(|time| FileTime::try_from(time).ok()) {
        Some(time) => about.created(time).written(time).changed(time).accessed(time),
        None => about,
    };
    let about = if entry.folder { about } else { about.attributes(READ_ONLY) };
    Some(PlaceholderCreateInfo::new(&entry.name).metadata(about).mark_in_sync().blob(path.into_bytes()))
}

fn possible(name: &str) -> bool {
    let start = name.split('.').next().unwrap_or(name).trim_end().to_ascii_uppercase();
    let device = matches!(start.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (start.len() == 4
            && (start.starts_with("COM") || start.starts_with("LPT"))
            && start.ends_with(|last: char| last.is_ascii_digit()));
    !name.is_empty()
        && !device
        && !name.ends_with(['.', ' '])
        && !name.contains(|c: char| c.is_control() || r#"<>:"/\|?*"#.contains(c))
        && name.encode_utf16().count() <= 255
}

fn refuse(error: &Error) -> CloudErrorKind {
    let (reason, kind) = match error {
        Error::Absent => ("it is not there", CloudErrorKind::NotInSync),
        Error::Login => ("the login is not accepted", CloudErrorKind::AuthenticationFailed),
        Error::Password | Error::NoVault { .. } | Error::Vault(_) => {
            ("the encrypted folder cannot be opened", CloudErrorKind::AuthenticationFailed)
        }
        Error::Damaged => ("the encrypted content is damaged", CloudErrorKind::Unsuccessful),
        Error::Refused(_) => ("the server refuses", CloudErrorKind::AccessDenied),
        Error::Unreachable(_) | Error::Address(_) => {
            ("the server is not reachable", CloudErrorKind::NetworkUnavailable)
        }
        _ => ("something else is wrong", CloudErrorKind::Unsuccessful),
    };
    tracing::warn!("something cannot be read: {reason}");
    kind
}

#[cfg(test)]
mod tests {
    use super::possible;

    #[test]
    fn only_names_that_windows_knows() {
        for name in ["Letter.txt", "Grüsse & more #1 100% 📎.txt", ".hidden", "CONTENT", "COM10", "a b"] {
            assert!(possible(name), "{name}");
        }
        for name in ["", "a:b", "what?", "a\\b", "CON", "con.txt", "LPT1", "end.", "end ", "tab\t"] {
            assert!(!possible(name), "{name}");
        }
    }
}
