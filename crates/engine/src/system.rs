//! What the engine wants from an operating system. The crate `mountli-system` has the answers.

use std::{path::PathBuf, sync::Arc};

use mountli_files::{Answer, Files, Look, Wish};
use mountli_storage::{Secrets, Target};
use tokio::{runtime::Handle, sync::watch};

/// One location, as a system gets it.
pub struct Setup<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub read_only: bool,
    pub files: Files,
}

/// One location for a system that works with the files in another process.
pub struct Order<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub read_only: bool,
    /// Names that are never uploaded.
    pub never: &'a [String],
    /// No content goes over a network that costs money, unless somebody asks for it.
    pub save_money: bool,
    pub target: &'a Target,
    pub secrets: &'a Secrets,
}

/// The files of a location in another process.
pub trait Desk: Send + Sync {
    /// Answers at once, with what was true a moment ago if need be. Only if it has to be true `now`, it may wait.
    fn look(&self, now: bool) -> mountli_storage::Result<Look>;

    fn ask(&self, wish: Wish) -> mountli_storage::Result<Answer>;
}

/// A location that another process has taken over.
pub struct HandedOver {
    pub shown: Box<dyn Shown>,
    pub desk: Arc<dyn Desk>,
}

pub trait System: Send + Sync {
    /// Whether the system has its own copies of the files, as Finder does. Then Mountli stores only changes.
    fn keeps_files(&self) -> bool {
        false
    }

    /// Whether a person can decide here that a file always stays on this device.
    fn can_keep(&self) -> bool {
        true
    }

    /// Whether the network costs money at the moment, as mobile data does, and every change of that. Nothing if this
    /// system does not say it.
    fn costly(&self) -> Option<watch::Receiver<bool>> {
        None
    }

    /// The same for a person who wants to choose. Another process may be the one that listens.
    fn knows_costs(&self) -> bool {
        self.costly().is_some()
    }

    /// Whether the photos of this device can go into a location by themselves.
    fn has_photos(&self) -> bool {
        false
    }

    /// Whether Mountli may see these photos. Only if somebody wants to be asked, the system does that, and this waits for
    /// the answer. On Android, the window does it itself.
    fn sees_photos(&self, _ask: bool) -> bool {
        true
    }

    /// Whether the program that works with the files gets little memory. Then it never gets the password of an encrypted
    /// folder, which takes 32 MB to use, but the finished key.
    fn has_little_memory(&self) -> bool {
        false
    }

    /// Whether a folder can be disconnected and come back later.
    fn can_pause(&self) -> bool {
        true
    }

    /// For a system that works with the files in a process of its own, as the iPhone does. Everybody else says nothing,
    /// and then the files are opened here.
    fn hand_over(&self, _: Order<'_>) -> Option<Result<HandedOver, String>> {
        None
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
