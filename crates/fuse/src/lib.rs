//! Shows a location as a folder on Linux, through FUSE 3. Read only for now.
//!
//! The kernel asks, one question after the other, and no answer may wait for the server on the thread that asks.
//! So everything that needs the network happens in tasks, and the kernel gets its answer from there.

#![cfg(target_os = "linux")]

mod files;
mod tree;

use std::{io, path::Path, process::Command};

use fuser::{BackgroundSession, Config, MountOption};
use mountli_storage::Storage;
use tokio::runtime::Handle;

const NOT_CONNECTED: i32 = rustix::io::Errno::NOTCONN.raw_os_error();

/// The folder is there until this is dropped.
pub struct Mount {
    session: BackgroundSession,
}

impl Mount {
    pub fn new(storage: Storage, folder: &Path, runtime: Handle) -> io::Result<Self> {
        clear(folder)?;
        std::fs::create_dir_all(folder)?;
        // What is in the folder would be hidden for as long as Mountli runs.
        if std::fs::read_dir(folder)?.next().is_some() {
            return Err(io::Error::new(io::ErrorKind::DirectoryNotEmpty, "The folder must be empty."));
        }
        let mut config = Config::default();
        config.mount_options = vec![
            MountOption::RO,
            MountOption::NoSuid,
            MountOption::NoDev,
            MountOption::DefaultPermissions,
            MountOption::FSName("mountli".to_owned()),
            MountOption::Subtype("mountli".to_owned()),
        ];
        let session = fuser::spawn_mount(files::Files::new(storage, runtime), folder, &config)?;
        Ok(Self { session })
    }

    pub fn end(self) -> io::Result<()> {
        self.session.umount_and_join()
    }
}

/// Takes the folder away from the system again, also if the Mountli that made it is long gone.
pub fn remove(folder: &Path) -> io::Result<()> {
    for program in ["fusermount3", "fusermount"] {
        let ended = Command::new(program).arg("-uz").arg("--").arg(folder).status();
        if ended.is_ok_and(|status| status.success()) {
            return Ok(());
        }
    }
    Err(io::Error::other("The folder could not be taken away."))
}

/// After a crash, the folder stays behind and answers every question with "not connected".
fn clear(folder: &Path) -> io::Result<()> {
    if folder.metadata().is_err_and(|error| error.raw_os_error() == Some(NOT_CONNECTED)) {
        tracing::warn!("cleaning up a folder that an earlier Mountli left behind");
        remove(folder)?;
    }
    Ok(())
}
