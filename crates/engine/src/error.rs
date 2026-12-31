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
}

impl Error {
    /// A short name that stays the same between versions. The interface decides by this, never by the message.
    pub fn code(&self) -> &'static str {
        match self {
            Self::InUse => "in-use",
            Self::TooNew { .. } => "too-new",
            Self::UnknownCall(_) => "unknown-call",
            Self::Invalid { .. } => "invalid",
            Self::Folder { .. } => "folder",
            Self::Database(_) => "database",
        }
    }
}

impl Serialize for Error {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        let mut out = serializer.serialize_struct("Error", 2)?;
        out.serialize_field("code", self.code())?;
        out.serialize_field("message", &self.to_string())?;
        out.end()
    }
}
