//! What the engine tells the outside. `src/lib/types.ts` describes the same shapes for the interface.
//!
//! These are facts, not sentences. The words belong to the interface, so that it can speak more than one language.

use std::collections::BTreeMap;

pub use mountli_storage::Provider;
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
pub enum Kind {
    File,
    Folder,
    Image,
}

/// What a person fills in for a location. Secrets go the other way never again.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Form {
    pub name: String,
    pub provider: Provider,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
    /// Empty ones stay as they are, if the location exists already.
    #[serde(default)]
    pub secrets: BTreeMap<String, String>,
    /// The number of a login in the browser. What came out of it goes before everything that was typed.
    #[serde(default)]
    pub login: Option<String>,
    #[serde(default)]
    pub read_only: bool,
    /// How much of this device it may use, in bytes.
    #[serde(default = "usual_limit")]
    pub limit: u64,
    /// Names that are never uploaded, such as `node_modules` or `*.tmp`.
    #[serde(default)]
    pub never: Vec<String>,
    /// All files are always on this device as well, and not only those that somebody has opened.
    #[serde(default)]
    pub everything: bool,
    /// Changes wait as long as the network costs money, and so does what is fetched ahead.
    #[serde(default)]
    pub save_money: bool,
    /// The folder that gets the photos and videos of this phone. Empty if they stay where they are.
    #[serde(default)]
    pub photos: String,
}

fn usual_limit() -> u64 {
    10_000_000_000
}

/// Something that needs a person. The interface decides by the code, and the message is for people.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub code: String,
    pub message: String,
    pub detail: Option<String>,
}

/// Two versions of one file. Both are kept until somebody decides.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// The version from this device, which carries the new name.
    pub id: u64,
    pub mine: String,
    pub other: String,
    pub at: u64,
}

/// A change that the server does not take.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Refused {
    pub name: String,
    pub reason: String,
}

/// One file or folder in a list.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    /// In seconds since 1970.
    pub modified: u64,
    pub place: Place,
    /// A person wants to have it on this device.
    pub kept: bool,
    /// Who has it open somewhere else, so that it can only be read. Empty if the server does not say who it is.
    pub taken: Option<String>,
}

/// What is in a folder, and the way to it from the top.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Listing {
    pub folder: u64,
    pub way: Vec<Step>,
    pub entries: Vec<Entry>,
}

/// Something that was found by its name.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Found {
    #[serde(flatten)]
    pub entry: Entry,
    pub folder: u64,
    /// The way to the folder, such as `/Work/Letters`.
    pub path: String,
}

/// An earlier version of a file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Version {
    pub id: String,
    pub size: u64,
    /// In seconds since 1970.
    pub modified: u64,
}

/// Something that was deleted on the server and can come back.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trashed {
    pub id: String,
    pub name: String,
    pub kind: Kind,
    /// The path of the folder that it was in.
    pub place: String,
    pub size: Option<u64>,
    /// In seconds since 1970. Not every service says it.
    pub deleted: Option<u64>,
}

/// The newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trash {
    pub items: Vec<Trashed>,
    /// The server has more than this.
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Step {
    pub id: u64,
    pub name: String,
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
    /// Everything else about it that is not secret, for the form.
    pub options: BTreeMap<String, String>,
    pub read_only: bool,
    /// Whether the storage may have earlier versions of a file.
    pub versions: bool,
    /// Whether what was deleted there can come back.
    pub trash: bool,
    /// Where the folder is on this device, if there is one.
    pub folder: Option<String>,
    /// Names that are never uploaded.
    pub never: Vec<String>,
    /// All files are always on this device as well.
    pub everything: bool,
    pub save_money: bool,
    pub photos: String,
    /// A person has disconnected it.
    pub paused: bool,
    pub problem: Option<Problem>,
    pub place: Place,
    /// Changes that are not on the server yet.
    pub waiting: Waiting,
    /// Files that were changed here and on the server.
    pub conflicts: Vec<Conflict>,
    pub refused: Vec<Refused>,
    /// What should always be on this device and cannot be fetched.
    pub missing: Vec<Refused>,
    /// Documents that are open here and somewhere else as well.
    pub shared: Vec<Shared>,
    /// So many deletions at once that somebody should have a look first.
    pub deletions: u32,
    /// Since when the server cannot be reached, in seconds since 1970.
    pub unreachable_since: Option<u64>,
    pub space: Space,
    /// The newest first.
    pub activity: Vec<Activity>,
    /// Files and folders that always stay on this device.
    pub kept: Vec<Kept>,
}

/// `who` is empty if the server does not say it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Shared {
    pub name: String,
    pub who: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    pub id: u64,
    pub name: String,
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    /// Files and folders that are new, changed, moved or deleted here.
    pub changes: u32,
    pub bytes: u64,
    /// For a network that costs nothing.
    pub saving: bool,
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

/// What is different from system to system.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Abilities {
    /// A person can choose files that always stay on this device.
    pub keep: bool,
    /// A location can be disconnected for a while.
    pub pause: bool,
    /// Mountli has the copies of the files itself, so a person can say how much space they may take.
    pub limit: bool,
    /// Locations and settings can be changed. A browser may be allowed to see files only.
    pub manage: bool,
    /// A folder of this computer can be a location as well. On a phone, no app sees the folders of the others.
    pub local: bool,
    /// This system says when the network costs money, as mobile data does.
    pub save_money: bool,
    /// There is a camera, and its photos can go into a location by themselves.
    pub photos: bool,
}

/// Everything the first screen needs.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub version: String,
    /// True while made-up locations are shown to try the interface.
    pub examples: bool,
    pub can: Abilities,
    pub settings: Settings,
    pub sign_in: SignIn,
    pub locations: Vec<Location>,
}

/// What works for a service that has a page of its own for the login, such as Dropbox.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SignIn {
    /// The browser is on the same computer, so it finds the way back to Mountli.
    pub here: bool,
    /// Mountli is registered with these. All others want a client ID of the person.
    pub known: Vec<Provider>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    System,
    Light,
    Dark,
}

/// A part of every day, in minutes since midnight. If it ends before it begins, it ends on the next day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Hours {
    pub from: u16,
    pub to: u16,
    /// Only from Monday to Friday.
    #[serde(default)]
    pub workdays: bool,
}

/// Fields that are missing get their default, so an older file stays readable.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Settings {
    pub theme: Theme,
    /// What all locations together may send in a second, in bytes. Zero is no limit.
    pub upload: u64,
    pub download: u64,
    /// When these limits count. Without it, always.
    pub hours: Option<Hours>,
    /// No notices of the system, such as for a conflict.
    pub quiet: bool,
    /// Nothing stands for the language of the system.
    pub language: Option<crate::Language>,
}
