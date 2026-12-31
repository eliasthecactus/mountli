//! What the engine tells the outside. `src/lib/types.ts` describes the same shapes for the interface.
//!
//! These are facts, not sentences. The words belong to the interface, so that it can speak more than one language.

use serde::{Deserialize, Serialize};

/// Where a file is. The interface draws this as two dots: the left one is this device, the right one is the server.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Place {
    /// The same version is here and on the server.
    Both,
    /// It is here and on its way to the server.
    Sending,
    /// It is only on the server. Opening it fetches it.
    Server,
    /// It was changed here and on the server. Both versions are kept.
    Conflict,
    /// The server cannot be reached. Changes wait here.
    Unreachable,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    WebDav,
    Sftp,
    S3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    File,
    Folder,
    Image,
}

/// One storage that Mountli shows as a folder.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Location {
    pub id: String,
    pub name: String,
    pub provider: Provider,
    /// The host, without a login.
    pub address: String,
    pub read_only: bool,
    pub place: Place,
    /// Changes that are not on the server yet.
    pub waiting: Waiting,
    /// Files that were changed here and on the server.
    pub conflicts: u32,
    /// Since when the server cannot be reached, in seconds since 1970.
    pub unreachable_since: Option<u64>,
    pub space: Space,
    /// The newest first.
    pub activity: Vec<Activity>,
    /// Files and folders that always stay on this device.
    pub kept: Vec<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    pub files: u32,
    pub bytes: u64,
}

/// How much of this device a location uses, in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Space {
    pub used: u64,
    pub limit: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Activity {
    pub name: String,
    pub kind: Kind,
    pub place: Place,
    #[serde(flatten)]
    pub event: Event,
}

/// Times are in seconds since 1970, sizes in bytes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "lowercase")]
pub enum Event {
    /// On its way to the server.
    Sending {
        percent: u8,
    },
    /// Its turn comes after the one before it.
    Queued {
        bytes: u64,
    },
    /// The server has confirmed it.
    Saved {
        at: u64,
        files: u32,
    },
    Opened {
        at: u64,
    },
    /// Known, but never fetched.
    Listed {
        bytes: u64,
    },
    /// Changed on both sides.
    Changed,
    /// Waits until the server answers again.
    Held,
}

/// Everything the first screen needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Overview {
    pub version: String,
    /// True while made-up locations are shown to try the interface.
    pub examples: bool,
    pub settings: Settings,
    pub locations: Vec<Location>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// Fields that are missing get their default, so an older file stays readable.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub theme: Theme,
}
