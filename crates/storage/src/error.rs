use opendal::ErrorKind;
use serde::{Deserialize, Serialize};

pub type Result<T> = std::result::Result<T, Error>;

/// What can go wrong. Mountli reacts to the kind of an error, never to its text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, thiserror::Error)]
pub enum Error {
    #[error("There is no such file or folder.")]
    Absent,
    /// Somebody else was faster. Nothing was replaced.
    #[error("The file was changed on the server in the meantime.")]
    Changed,
    #[error("Something with this name already exists.")]
    Exists,
    #[error("The server does not accept the login.")]
    Login,
    #[error("The server refuses this: {0}")]
    Refused(String),
    /// On the server, somebody has locked the file. The name is empty if the server does not say who it is.
    #[error("{} has this file open.", if .0.is_empty() { "Somebody else" } else { .0 })]
    Locked(String),
    #[error("The storage is full.")]
    Full,
    #[error("The server is not reachable: {0}")]
    Unreachable(String),
    #[error("This cannot be used: {0}")]
    Address(String),
    /// The first connection, or somebody is in between. Only a person can decide that.
    #[error("The server shows the key {0}. Is this the right server?")]
    Fingerprint(String),
    /// The server is fine with the login, but the folder on it is encrypted with another password.
    #[error("The password of the encrypted folder is wrong.")]
    Password,
    /// There should be an encrypted folder. A new one may only be created where nothing else is.
    #[error("There is no encrypted folder here.")]
    NoVault { empty: bool },
    #[error("This encrypted folder cannot be used: {0}.")]
    Vault(String),
    /// Somebody changed the encrypted content without the key, or a part of it is missing.
    #[error("The encrypted content is damaged.")]
    Damaged,
    /// The server keeps nothing that was deleted, or does not show it.
    #[error("There is no trash.")]
    NoTrash,
    /// What should come back from the trash has no place to go to.
    #[error("The folder that it was in does not exist any more.")]
    NoFolder,
    #[error("This device has a problem: {0}")]
    Here(String),
}

impl Error {
    /// A short name that never changes, for programs and for the log, which contains no names and no addresses.
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Absent => "absent",
            Self::Changed => "changed",
            Self::Exists => "exists",
            Self::Login => "login",
            Self::Refused(_) => "refused",
            Self::Locked(_) => "locked",
            Self::Full => "full",
            Self::Unreachable(_) => "unreachable",
            Self::Address(_) => "address",
            Self::Fingerprint(_) => "fingerprint",
            Self::Password => "vault-password",
            Self::NoVault { empty: true } => "vault-empty",
            Self::NoVault { empty: false } => "vault-missing",
            Self::Vault(_) => "vault-unusable",
            Self::Damaged => "damaged",
            Self::NoTrash => "no-trash",
            Self::NoFolder => "no-folder",
            Self::Here(_) => "here",
        }
    }
}

/// Answers with the status 403 that are about the login, and not about a single file.
const LOGIN: [&str; 7] = [
    "InvalidAccessKeyId",
    "SignatureDoesNotMatch",
    "AuthenticationFailed",
    "InvalidToken",
    "ExpiredToken",
    "invalid_grant",
    "RequestTimeTooSkewed",
];

impl From<opendal::Error> for Error {
    fn from(error: opendal::Error) -> Self {
        let text = error.to_string();
        match error.kind() {
            ErrorKind::NotFound => Self::Absent,
            ErrorKind::ConditionNotMatch => Self::Changed,
            // The file ends before the part that was asked for, so it is not the one that somebody saw.
            ErrorKind::RangeNotSatisfied => Self::Changed,
            ErrorKind::Unexpected if text.contains("reader got too little data") => Self::Changed,
            ErrorKind::AlreadyExists => Self::Exists,
            ErrorKind::PermissionDenied if !text.contains("status: 403") => Self::Login,
            ErrorKind::PermissionDenied if LOGIN.iter().any(|name| text.contains(name)) => Self::Login,
            ErrorKind::PermissionDenied => Self::Refused("no permission".to_owned()),
            ErrorKind::Unsupported | ErrorKind::IsADirectory | ErrorKind::NotADirectory | ErrorKind::IsSameFile => {
                Self::Refused(error.message().to_owned())
            }
            ErrorKind::ConfigInvalid => Self::Address(error.message().to_owned()),
            _ if text.contains("status: 423") => Self::Locked(String::new()),
            _ if text.contains("status: 413") => {
                Self::Refused("the server does not take files of this size".to_owned())
            }
            _ if text.contains("status: 507") || text.contains("QuotaExceeded") => Self::Full,
            // Everything unknown counts as a server that is gone, never as a file that is gone.
            _ => Self::Unreachable(shorten(&text)),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(error: std::io::Error) -> Self {
        match error.downcast::<opendal::Error>() {
            Ok(error) => error.into(),
            Err(error) => Self::Unreachable(error.to_string()),
        }
    }
}

/// Some servers answer with a whole web page.
fn shorten(text: &str) -> String {
    match text.char_indices().nth(300) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}
