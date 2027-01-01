//! Shows a location as a folder on Windows, through the Cloud Files interface that OneDrive uses. Read only for now.
//!
//! Windows keeps the folder itself, with entries that have a name and a size but no content. When a program reads such
//! a file, Windows asks for the missing part and keeps it.

#![cfg(windows)]

mod files;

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
        SyncRootId::from_path(&folder)?.unregister()?;
    }
    Ok(())
}

/// Whether Windows knows this folder, and whether it is one of Mountli's.
fn registered(folder: &Path) -> Option<bool> {
    let id = SyncRootId::from_path(folder).ok()?;
    Some(id.to_components().0.to_string_lossy() == PROVIDER)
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
        // Only the parts that a program reads are fetched, not the whole file.
        .with_hydration_type(HydrationType::Partial)
        .with_population_type(PopulationType::Full)
        .with_path(folder)?;
    let id = SyncRootIdBuilder::new(PROVIDER)
        .user_security_id(SecurityId::current_user()?)
        .account_name(account(folder))
        .build();
    id.register(info).map_err(|error| io::Error::other(format!("Windows does not accept the folder: {error}")))
}

/// Windows wants a name for each folder that stays the same, and that contains no `!`.
fn account(folder: &Path) -> String {
    let path = folder.to_string_lossy().to_lowercase();
    let sum =
        path.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |sum, byte| (sum ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3));
    format!("{sum:016x}")
}
