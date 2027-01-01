use std::path::PathBuf;

use serde::{Serialize, Serializer, ser::SerializeStruct};

pub type Result<T> = std::result::Result<T, Error>;

/// What can go wrong, in words that can be shown to a person.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Mountli is already running with this data. Close it there first.")]
    InUse,
    #[error("This data was written by a newer version of Mountli (format {found}, this version knows {known}).")]
    TooNew { found: u32, known: u32 },
    #[error("There is no call named {0:?}.")]
    UnknownCall(String),
    #[error("The call {call:?} got something it does not understand: {reason}")]
    Invalid { call: String, reason: String },
    #[error("Mountli cannot use the folder {path}: {source}")]
    Folder { path: PathBuf, source: std::io::Error },
    #[error("The database reported a problem: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("There is no location or file like this.")]
    Unknown,
    #[error("The logins cannot be opened: {0}")]
    Vault(String),
    /// The system could not show the folder.
    #[error("The folder cannot be shown: {0}")]
    System(String),
    #[error("{0} changes are not on the server yet. They would be lost.")]
    Waiting(usize),
    #[error("The login was refused in the browser.")]
    Declined,
    #[error("Nobody confirmed the login in the browser in time. Please start again.")]
    Late,
    #[error("This login is over. Please sign in again.")]
    Over,
    #[error("The stored login belongs to the old address. Please enter it again for the new one.")]
    Again,
    #[error("This login only works in the Mountli app on a computer, because the browser has to find the way back.")]
    OtherBrowser,
    #[error("Another program uses the port {0} of this computer, which the login needs. Close it and try again.")]
    Port(u16),
    #[error("These locations are made up. Hide the examples first.")]
    Examples,
    #[error("{pattern:?} does not work: {reason}.")]
    Pattern { pattern: String, reason: &'static str },
    #[error("This file is not from Mountli, or it is damaged.")]
    NoMountliFile,
    #[error("This file comes from a newer version of Mountli. Update this one first.")]
    NewerFile,
    #[error("{}", if *wrong { "This is not the password of the file, or somebody has changed the file." } else { "The file has logins in it, and needs its password." })]
    FilePassword { wrong: bool },
    #[error("A password for the file needs at least {} signs.", crate::moving::SHORTEST)]
    ShortPassword,
    #[error(transparent)]
    Storage(#[from] mountli_storage::Error),
}

impl Error {
    /// What a program needs to go on, such as the key that a server shows.
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Storage(mountli_storage::Error::Fingerprint(key)) => Some(key),
            _ => None,
        }
    }

    /// A short name that stays the same between versions. The interface decides by this, never by the message.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InUse => "in-use",
            Self::TooNew { .. } => "too-new",
            Self::UnknownCall(_) => "unknown-call",
            Self::Invalid { .. } => "invalid",
            Self::Folder { .. } => "folder",
            Self::Database(_) => "database",
            Self::Unknown => "unknown",
            Self::Vault(_) => "vault",
            Self::System(_) => "system",
            Self::Waiting(_) => "waiting",
            Self::Declined => "login-declined",
            Self::Late => "login-late",
            Self::Over => "login-over",
            Self::Again => "login-again",
            Self::OtherBrowser => "login-elsewhere",
            Self::Port(_) => "login-port",
            Self::Examples => "examples",
            Self::Pattern { .. } => "pattern",
            Self::NoMountliFile => "file-unknown",
            Self::NewerFile => "file-newer",
            Self::FilePassword { wrong: false } => "file-password",
            Self::FilePassword { wrong: true } => "file-password-wrong",
            Self::ShortPassword => "file-password-short",
            Self::Storage(error) => error.kind(),
        }
    }
}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("Error", 3)?;
        out.serialize_field("code", self.code())?;
        out.serialize_field("message", &self.to_string())?;
        out.serialize_field("detail", &self.detail())?;
        out.end()
    }
}
