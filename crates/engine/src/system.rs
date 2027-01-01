//! What the engine wants from an operating system. The crate `mountli-system` has the answers.

use std::path::PathBuf;

use mountli_files::Files;
use tokio::runtime::Handle;

/// One location, as a system gets it.
pub struct Setup<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub read_only: bool,
    pub files: Files,
}

pub trait System: Send + Sync {
    /// Whether the system has its own copies of the files, as Finder does. Then Mountli stores only changes.
    fn keeps_files(&self) -> bool {
        false
    }

    /// Shows a location in the file manager.
    fn show(&self, setup: Setup<'_>, runtime: &Handle) -> Result<Box<dyn Shown>, String>;

    /// Whatever belongs to other locations than these is left over and can go. Called after the start, and when a
    /// location is removed while it is paused.
    fn only(&self, _ids: &[&str]) {}
}

/// The folder is there as long as this is.
pub trait Shown: Send + Sync {
    /// Where the folder is, for the button that opens it.
    fn folder(&self) -> Option<PathBuf>;

    /// What a person has to do before the folder works, if there is something.
    fn problem(&self) -> Option<String> {
        None
    }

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
