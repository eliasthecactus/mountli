//! One entry of the folder, as Windows has it: what it is, and how it is changed.

use std::{
    fs::{self, File},
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        process::CommandExt,
    },
    path::Path,
    process::{Command, Stdio},
    time::SystemTime,
};

use cloud_filter::{
    ext::FileExt,
    metadata::Metadata,
    placeholder::{ConvertOptions, PinOptions, PinState, Placeholder, UpdateOptions},
    placeholder_create_info::PlaceholderCreateInfo,
    utility::FileTime,
};
use mountli_files::Item;

use crate::native;

const FILE_READ_DATA: u32 = 0x1;
const FILE_READ_ATTRIBUTES: u32 = 0x80;
const WRITE_DAC: u32 = 0x4_0000;
const SYNCHRONIZE: u32 = 0x10_0000;

const SHARE_READ: u32 = 0x1;
const SHARE_WRITE: u32 = 0x2;
const SHARE_DELETE: u32 = 0x4;

const BACKUP_SEMANTICS: u32 = 0x0200_0000;
const OPEN_REPARSE_POINT: u32 = 0x0020_0000;

pub const READ_ONLY: u32 = 0x1;
const DIRECTORY: u32 = 0x10;
const REPARSE_POINT: u32 = 0x400;

const ERROR_INVALID_FUNCTION: i32 = 1;
const ERROR_INVALID_HANDLE: i32 = 6;
pub const ERROR_SHARING_VIOLATION: i32 = 32;
pub const ERROR_LOCK_VIOLATION: i32 = 33;

/// Windows packs its own errors into other numbers. Unpacked, they say what they are.
pub fn plain(error: windows::core::Error) -> io::Error {
    const WINDOWS: u32 = 0x8007_0000;
    match error.code().0 as u32 {
        code if code & 0xFFFF_0000 == WINDOWS => io::Error::from_raw_os_error((code & 0xFFFF) as i32),
        _ => error.into(),
    }
}

/// What Mountli writes down in every entry: what it is, and where and how it was when both sides were the same. What
/// is different from that was changed here or on the server, and is still to be brought over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub id: u64,
    pub edition: u64,
    pub parent: u64,
    pub kept: bool,
    /// Only for files. The time is in milliseconds since 1970, or 0 if the server does not say it.
    pub size: u64,
    pub modified: u64,
    pub name: String,
}

const MARK: &str = "mountli 1";

impl Note {
    pub fn of(item: &Item) -> Self {
        Self {
            id: item.id,
            edition: item.edition,
            parent: item.parent,
            kept: item.kept,
            size: item.size,
            modified: if item.folder { 0 } else { millis(item.modified) },
            name: item.name.clone(),
        }
    }

    pub fn write(&self) -> Vec<u8> {
        let Self { id, edition, parent, kept, size, modified, name } = self;
        let kept = u8::from(*kept);
        format!("{MARK}\n{id}\n{edition}\n{parent}\n{kept}\n{size}\n{modified}\n{name}").into_bytes()
    }

    pub fn read(bytes: &[u8]) -> Option<Self> {
        let mut parts = std::str::from_utf8(bytes).ok()?.splitn(8, '\n');
        if parts.next()? != MARK {
            return None;
        }
        let mut number = || parts.next()?.parse::<u64>().ok();
        let (id, edition, parent, kept) = (number()?, number()?, number()?, number()? == 1);
        let (size, modified) = (number()?, number()?);
        Some(Self { id, edition, parent, kept, size, modified, name: parts.next()?.to_owned() })
    }
}

pub fn millis(time: SystemTime) -> u64 {
    time.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default().as_millis() as u64
}

#[derive(Debug)]
pub struct Found {
    /// As it is written on the disk, with capital and small letters. Nothing if it is no real text.
    pub name: Option<String>,
    pub folder: bool,
    /// Nothing for an entry that Mountli does not know yet.
    pub note: Option<Note>,
    /// What Windows believes: that nobody has changed it since Mountli said that both sides are the same. It does not
    /// notice when a program only adds something at the end, so [`Found::changed`] does not rely on it.
    pub in_sync: bool,
    /// All of its content is here. For a folder: all of its names.
    pub whole: bool,
    /// Programs have written something into it since then.
    pub written: bool,
    pub pin: PinState,
    pub size: u64,
    pub modified: SystemTime,
    pub usn: i64,
}

impl Found {
    /// Whether programs have changed the content of this file since it was as the note says.
    pub fn changed(&self, base: &Note) -> bool {
        let other_time = base.modified != 0 && millis(self.modified) != base.modified;
        let touched = other_time || self.size != base.size || (self.written && !self.in_sync);
        // Without content, only something like the time was changed.
        touched && (self.whole || self.written || self.size != base.size)
    }
}

/// `None` if there is nothing, or something that is no file and no folder, such as a link.
pub fn look(path: &Path) -> io::Result<Option<Found>> {
    let file = match open(path, FILE_READ_ATTRIBUTES, SHARE_READ | SHARE_WRITE | SHARE_DELETE) {
        Ok(file) => file,
        Err(error) if is_absent(&error) => return Ok(None),
        Err(error) => return Err(error),
    };
    let about = file.metadata()?;
    let usn = file.usn().map_err(plain)?;
    let name = native::real_path(&file)?.file_name().and_then(|name| name.to_str()).map(str::to_owned);
    let placeholder = Placeholder::from(file);
    let info = placeholder.info().map_err(plain)?;
    if info.is_none() && about.file_attributes() & REPARSE_POINT != 0 {
        return Ok(None);
    }
    let state = placeholder.state().map_err(plain)?;
    Ok(Some(Found {
        name,
        folder: about.file_attributes() & DIRECTORY != 0,
        note: info.as_ref().and_then(|info| Note::read(info.blob())),
        in_sync: info.as_ref().is_some_and(|info| info.is_in_sync()),
        whole: state.is_none_or(|state| !state.partial() && !state.partial_on_disk()),
        written: info.as_ref().is_some_and(|info| info.modified_data_size() > 0),
        pin: info.map_or(PinState::Unspecified, |info| info.pin_state()),
        size: about.file_size(),
        modified: about.modified()?,
        usn,
    }))
}

/// The number that Windows gives to every change of a file.
pub fn usn(path: &Path) -> io::Result<i64> {
    open(path, FILE_READ_ATTRIBUTES, SHARE_READ | SHARE_WRITE | SHARE_DELETE)?.usn().map_err(plain)
}

/// What Windows knows about the folder of a cloud program.
pub struct Root {
    /// The name of the program.
    pub provider: String,
    /// The number of the folder itself. Another folder with the same name has another one.
    pub number: u64,
    /// What the program has left there.
    pub blob: Vec<u8>,
}

pub fn root(folder: &Path) -> io::Result<Option<Root>> {
    let folder = open(folder, FILE_READ_ATTRIBUTES, SHARE_READ | SHARE_WRITE | SHARE_DELETE)?;
    let info = match folder.sync_root_info().map_err(plain) {
        // The part of Windows that answers this is only there where cloud programs are.
        Err(error) if error.raw_os_error() == Some(ERROR_INVALID_FUNCTION) => None,
        answer => answer?,
    };
    Ok(info.map(|info| Root {
        provider: info.provider_name().to_string_lossy(),
        number: info.file_id(),
        blob: info.blob().to_vec(),
    }))
}

pub fn is_absent(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory)
}

/// Another program has it open. That ends some time.
pub fn is_in_use(error: &io::Error) -> bool {
    // The handle of somebody who has a file alone is not valid any more as soon as another program wants to have it.
    matches!(error.raw_os_error(), Some(ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION | ERROR_INVALID_HANDLE))
}

/// Never follows a link, and never asks for content.
fn open(path: &Path, access: u32, share: u32) -> io::Result<File> {
    fs::OpenOptions::new()
        .access_mode(access | SYNCHRONIZE)
        .share_mode(share)
        .custom_flags(BACKUP_SEMANTICS | OPEN_REPARSE_POINT)
        .open(path)
}

/// Whether the last program that writes has closed the file.
pub fn nobody_writes(path: &Path) -> io::Result<bool> {
    match open(path, FILE_READ_DATA | FILE_READ_ATTRIBUTES, SHARE_READ | SHARE_DELETE) {
        Ok(_) => Ok(true),
        Err(error) if is_in_use(&error) => Ok(false),
        Err(error) => Err(error),
    }
}

/// How an entry has to look.
pub fn metadata(item: &Item, read_only: bool) -> Metadata {
    let about = if item.folder { Metadata::directory() } else { Metadata::file().size(item.size) };
    let about = match FileTime::try_from(item.modified).ok().filter(|_| item.modified != SystemTime::UNIX_EPOCH) {
        Some(time) => about.created(time).written(time).changed(time).accessed(time),
        None => about,
    };
    if read_only && !item.folder { about.attributes(READ_ONLY) } else { about }
}

/// A new entry without content. Windows asks for that later.
pub fn placeholder(item: &Item, read_only: bool) -> PlaceholderCreateInfo {
    PlaceholderCreateInfo::new(&item.name)
        .metadata(metadata(item, read_only))
        .mark_in_sync()
        .blob(Note::of(item).write())
}

pub fn create(folder: &Path, item: &Item, read_only: bool) -> io::Result<()> {
    placeholder(item, read_only).create(folder).map_err(plain)?;
    Ok(())
}

/// Others who open the file now wait for a moment, instead of getting an error. If somebody has it open already, this
/// is an error here.
fn alone(path: &Path, folder: bool) -> io::Result<Placeholder> {
    let options = Placeholder::options().write_access();
    match if folder { options } else { options.exclusive() }.open(path).map_err(plain) {
        // For a file that may not be changed, Windows wants another way.
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            let share = if folder { SHARE_READ | SHARE_WRITE | SHARE_DELETE } else { 0 };
            Ok(open(path, FILE_READ_DATA | FILE_READ_ATTRIBUTES | WRITE_DAC, share)?.into())
        }
        answer => answer,
    }
}

/// Says that both sides are the same. Answers with `false`, and only leaves the note, if somebody has changed the
/// entry after `usn`.
pub fn agree(path: &Path, folder: bool, note: &Note, usn: i64) -> io::Result<bool> {
    let mut entry = alone(path, folder)?;
    let same = folder || native::as_file(&entry, |file| file.usn().map_err(plain))? == usn;
    let blob = note.write();
    if entry.info().map_err(plain)?.is_none() {
        let options = ConvertOptions::default().blob(blob);
        entry.convert_to_placeholder(if same { options.mark_in_sync() } else { options }, None).map_err(plain)?;
    } else {
        let options = UpdateOptions::default().blob(&blob);
        entry.update(if same { options.mark_in_sync() } else { options }, None).map_err(plain)?;
    }
    Ok(same)
}

/// Only leaves a note, for an entry that was changed here and is not taken over yet.
pub fn remember(path: &Path, folder: bool, note: &Note) -> io::Result<()> {
    alone(path, folder)?.update(UpdateOptions::default().blob(&note.write()), None).map_err(plain)?;
    Ok(())
}

/// The server has another version. Fails if somebody has changed the file here after it was `found`.
pub fn renew(path: &Path, found: &Found, note: &Note, item: &Item, read_only: bool) -> io::Result<()> {
    let blob = note.write();
    let options = UpdateOptions::default().metadata(metadata(item, read_only)).blob(&blob);
    empty(path, found, options.mark_in_sync())
}

/// Takes the content away. Fails if somebody has changed the file here after it was `found`.
pub fn free(path: &Path, found: &Found) -> io::Result<()> {
    empty(path, found, UpdateOptions::default())?;
    pin(path, false, PinState::Unspecified)
}

fn empty(path: &Path, found: &Found, options: UpdateOptions<'_>) -> io::Result<()> {
    let info = alone(path, false)?.info().map_err(plain)?;
    // Windows never takes the content away from a file that should always be here.
    let pinned = info.is_some_and(|info| matches!(info.pin_state(), PinState::Pinned));
    if pinned {
        pin(path, false, PinState::Unspecified)?;
    }
    let emptied = alone(path, false).and_then(|mut entry| {
        // As long as this is open, nobody writes.
        let about = native::as_file(&entry, File::metadata)?;
        if about.file_size() != found.size || about.modified()? != found.modified {
            return Err(io::Error::from_raw_os_error(ERROR_SHARING_VIOLATION));
        }
        entry.update(options.update_if_in_sync().dehydrate(), None).map_err(plain)?;
        Ok(())
    });
    if pinned && emptied.is_err() {
        pin(path, false, PinState::Pinned)?;
    }
    emptied
}

pub fn pin(path: &Path, folder: bool, state: PinState) -> io::Result<()> {
    let options = Placeholder::options().write_access();
    let mut entry = match options.open(path).map_err(plain) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => alone(path, folder)?,
        answer => answer?,
    };
    entry.mark_pin(state, PinOptions::default()).map_err(plain)?;
    Ok(())
}

/// Brings all of the content here. This takes as long as the server needs.
pub fn fetch(path: &Path) -> io::Result<()> {
    let share = SHARE_READ | SHARE_WRITE | SHARE_DELETE;
    Placeholder::from(open(path, FILE_READ_DATA | FILE_READ_ATTRIBUTES, share)?).hydrate(0..).map_err(plain)
}

/// From now on, Windows shows the folder without asking.
pub fn complete(path: &Path) -> io::Result<()> {
    alone(path, true)?.update(UpdateOptions::default().has_no_children(), None).map_err(plain)?;
    Ok(())
}

/// Whether programs may write into this file.
pub fn protect(path: &Path, read_only: bool) -> io::Result<()> {
    let mut permissions = fs::symlink_metadata(path)?.permissions();
    if permissions.readonly() == read_only {
        return Ok(());
    }
    permissions.set_readonly(read_only);
    fs::set_permissions(path, permissions)
}

/// Whether programs may put something into this folder, and into all folders in it. Mountli can still do it, as Windows
/// lets a cloud program in if it may change the rights.
pub fn close(folder: &Path, closed: bool) -> io::Result<()> {
    const EVERYBODY: &str = "*S-1-1-0";
    const NO_WINDOW: u32 = 0x0800_0000;
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let mut command = Command::new(Path::new(&system).join(r"System32\icacls.exe"));
    command.arg(folder);
    if closed {
        // No new files and no new folders, here and in all folders below.
        command.args(["/deny", &format!("{EVERYBODY}:(CI)(WD,AD)")]);
    } else {
        command.args(["/remove:d", EVERYBODY]);
    }
    let output = command.creation_flags(NO_WINDOW).stdin(Stdio::null()).output()?;
    if output.status.success() { Ok(()) } else { Err(io::Error::other("the rights of the folder cannot be changed")) }
}

/// Deletes a file, also one that may not be changed.
pub fn delete(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            protect(path, false)?;
            fs::remove_file(path)
        }
        answer => answer,
    }
}

/// Whether Windows can have a file with this name.
pub fn possible(name: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_names_that_windows_knows() {
        for name in ["Letter.txt", "Grüsse & more #1 100% 📎.txt", ".hidden", "CONTENT", "COM10", "a b"] {
            assert!(possible(name), "{name}");
        }
        for name in ["", "a:b", "what?", "a\\b", "CON", "con.txt", "LPT1", "end.", "end ", "tab\t"] {
            assert!(!possible(name), "{name}");
        }
    }

    #[test]
    fn a_note_says_the_same_later() {
        let name = "Grüsse, 1\n2.txt".to_owned();
        let note = Note { id: 7, edition: 3, parent: 1, kept: true, size: 5, modified: 1_700_000_000_000, name };
        assert_eq!(Note::read(&note.write()), Some(note));
        assert_eq!(Note::read(b"/Letter.txt"), None);
        assert_eq!(Note::read(b""), None);
    }
}
