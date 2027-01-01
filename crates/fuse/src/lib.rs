//! Shows a location as a folder on Linux, through FUSE 3.
//!
//! The kernel asks, one question after the other, and no answer may wait for the server on the thread that asks.
//! So everything that needs the network happens in tasks, and the kernel gets its answer from there.

#![cfg(target_os = "linux")]

mod files;

use std::{ffi::OsStr, io, path::Path, process::Command};

use fuser::{BackgroundSession, Config, INodeNo, MountOption, Notifier};
use mountli_files::{Change, Files};
use tokio::{runtime::Handle, sync::broadcast::error::RecvError, task::JoinHandle};

const NOT_CONNECTED: i32 = rustix::io::Errno::NOTCONN.raw_os_error();

/// The folder is there until this is dropped.
pub struct Mount {
    session: BackgroundSession,
    files: Files,
    teller: JoinHandle<()>,
}

impl Mount {
    /// `name` is what file managers show.
    pub fn new(files: Files, name: &str, folder: &Path, read_only: bool, runtime: Handle) -> io::Result<Self> {
        clear(folder)?;
        std::fs::create_dir_all(folder)?;
        // What is in the folder would be hidden for as long as Mountli runs.
        if std::fs::read_dir(folder)?.next().is_some() {
            return Err(io::Error::new(io::ErrorKind::DirectoryNotEmpty, "The folder must be empty."));
        }
        let mut config = Config::default();
        config.mount_options = vec![
            MountOption::NoSuid,
            MountOption::NoDev,
            MountOption::DefaultPermissions,
            MountOption::FSName(name.replace(',', " ")),
            MountOption::Subtype("mountli".to_owned()),
        ];
        if read_only {
            config.mount_options.push(MountOption::RO);
        }
        let answers = files::Answers::new(files.clone(), runtime.clone());
        let session = fuser::spawn_mount(answers, folder, &config)?;
        let teller = runtime.spawn(tell(files.clone(), session.notifier()));
        Ok(Self { session, files, teller })
    }

    /// Fails as long as a program uses the folder.
    pub fn end(self) -> io::Result<()> {
        self.teller.abort();
        let ended = self.session.umount_and_join();
        // Whatever happens with the folder, changes are safe first.
        self.files.settle().map_err(io::Error::other)?;
        ended
    }
}

/// Tells the kernel about changes that did not come from it. Otherwise it would show old names and content.
async fn tell(files: Files, kernel: Notifier) {
    let mut changes = files.changes();
    loop {
        let change = match changes.recv().await {
            Ok(change) => change,
            // Too much at once. What the kernel knows is old after a second anyway.
            Err(RecvError::Lagged(_)) => continue,
            Err(RecvError::Closed) => return,
        };
        // The kernel may be waiting for one of our answers right now, so this must not happen in between.
        let kernel = kernel.clone();
        let told = tokio::task::spawn_blocking(move || match change {
            Change::Name { parent, name } => kernel.inval_entry(INodeNo(parent), OsStr::new(&name)),
            Change::Content { id } => kernel.inval_inode(INodeNo(id), 0, 0),
            Change::Free { .. } | Change::Keep { .. } | Change::Status => Ok(()),
        });
        // An error only means that the kernel did not know it.
        let _ = told.await;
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
