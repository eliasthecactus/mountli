//! What the engine wants from an operating system. `mountli-desktop` and the phones fill it in.

use std::path::PathBuf;

use mountli_files::Files;
use mountli_storage::{Secrets, Target};
use tokio::runtime::Handle;

/// One location, as a system gets it.
pub struct Setup<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub read_only: bool,
    pub target: &'a Target,
    pub secrets: &'a Secrets,
    /// Empty if the system keeps the files itself, see [`System::keeps_files`].
    pub files: Option<Files>,
}

pub trait System: Send + Sync {
    /// Whether the system stores files and changes on its own, as Finder does. Then the engine opens nothing.
    fn keeps_files(&self) -> bool {
        false
    }

    /// Shows a location in the file manager.
    fn show(&self, setup: Setup<'_>, runtime: &Handle) -> Result<Box<dyn Shown>, String>;

    /// Called once after the start: whatever belongs to other locations than these is left over and can go.
    fn only(&self, _ids: &[&str]) {}
}

/// The folder is there as long as this is.
pub trait Shown: Send + Sync {
    /// Where the folder is, for the button that opens it.
    fn folder(&self) -> Option<PathBuf>;

    /// Takes the folder away. Changes that are still waiting stay on this device.
    fn end(self: Box<Self>) -> Result<(), String>;

    /// Takes everything away, because the location was removed.
    fn remove(self: Box<Self>) -> Result<(), String> {
        self.end()
    }
}

/// No folders at all, only the interface. For the web client on a server, and for tests.
pub struct Nothing;

impl System for Nothing {
    fn show(&self, _: Setup<'_>, _: &Handle) -> Result<Box<dyn Shown>, String> {
        Ok(Box::new(Nothing))
    }
}

impl Shown for Nothing {
    fn folder(&self) -> Option<PathBuf> {
        None
    }

    fn end(self: Box<Self>) -> Result<(), String> {
        Ok(())
    }
}
