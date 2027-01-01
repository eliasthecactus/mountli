//! Shows a location as a folder on Windows, through the Cloud Files interface that OneDrive uses. Read only for now.
//!
//! Windows keeps the folder itself, with entries that have a name and a size but no content. When a program reads such
//! a file, Windows asks for the missing part and keeps it.

#![cfg(windows)]

mod files;
mod native;

use std::{
    io,
    path::{Path, absolute},
};

use cloud_filter::root::{
    Connection, HydrationType, PopulationType, SecurityId, Session, SyncRootId, SyncRootIdBuilder, SyncRootInfo,
};
use mountli_storage::Storage;
use tokio::runtime::Handle;

const PROVIDER: &str = "Mountli";

/// Files can be read until this is dropped. The folder stays after that, as with every program of this kind, and works
/// again with the next `Mount`.
pub struct Mount {
    connection: Connection<files::Files>,
}

impl Mount {
    pub fn new(storage: Storage, folder: &Path, runtime: Handle) -> io::Result<Self> {
        let folder = absolute(folder)?;
        std::fs::create_dir_all(&folder)?;
        match registered(&folder) {
            Some(true) => {}
            Some(false) => return Err(io::Error::other("This folder already belongs to another cloud program.")),
            None => register(&folder)?,
        }
        let connection = Session::new()
            .connect(&folder, files::Files::new(storage, runtime))
            .map_err(|error| io::Error::other(format!("Windows does not connect the folder: {error}")))?;
        Ok(Self { connection })
    }

    pub fn end(self) -> io::Result<()> {
        drop(self.connection);
        Ok(())
    }
}

/// Takes the folder away from Windows again. Files that were read completely stay behind as ordinary files.
pub fn remove(folder: &Path) -> io::Result<()> {
    let folder = absolute(folder)?;
    if registered(&folder) == Some(true) {
        id(&folder)?.unregister()?;
    }
    Ok(())
}

/// Whether Windows knows this folder, and whether it is one of Mountli's.
fn registered(folder: &Path) -> Option<bool> {
    native::provider(folder).map(|provider| provider == PROVIDER)
}

fn id(folder: &Path) -> io::Result<SyncRootId> {
    let user = SecurityId::current_user()?;
    Ok(SyncRootIdBuilder::new(PROVIDER).user_security_id(user).account_name(account(folder)).build())
}

fn register(folder: &Path) -> io::Result<()> {
    // Windows would mix what is there with what is on the server.
    if std::fs::read_dir(folder)?.next().is_some() {
        return Err(io::Error::new(io::ErrorKind::DirectoryNotEmpty, "The folder must be empty."));
    }
    let name = folder.file_name().unwrap_or(PROVIDER.as_ref());
    let info = SyncRootInfo::default()
        .with_display_name(name)
        .with_icon(r"%SystemRoot%\system32\imageres.dll,-1043")
        .with_version(env!("CARGO_PKG_VERSION"))
        // A program gets the first byte of a file when all of it is here. `Progressive` would hand over each part at
        // once, but then most programs cannot copy a file (error 379), and the process of a Mountli that is ended
        // during a transfer does not disappear.
        .with_hydration_type(HydrationType::Full)
        .with_population_type(PopulationType::Full)
        .with_path(folder)?;
    id(folder)?.register(info).map_err(|error| io::Error::other(format!("Windows does not accept the folder: {error}")))
}

/// Windows wants a name for each folder that stays the same, and that contains no `!`.
fn account(folder: &Path) -> String {
    let path = folder.to_string_lossy().to_lowercase();
    let sum =
        path.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |sum, byte| (sum ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3));
    format!("{sum:016x}")
}
