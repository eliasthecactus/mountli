//! Which storage, and how to reach it.

use std::{collections::BTreeMap, fmt};

use percent_encoding::percent_decode_str;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::{Error, Result, VAULT, VAULT_OPTIONS};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    WebDav,
    Sftp,
    Ftp,
    Smb,
    S3,
    Azure,
    Gcs,
    Swift,
    Seafile,
    Koofr,
    PCloud,
    Dropbox,
    GoogleDrive,
    OneDrive,
    /// A folder of this computer.
    Local,
}

/// Everything about a storage that is not secret. It may be written to the disk as it is.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Target {
    pub provider: Provider,
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

/// Passwords and keys, by name. They belong into the safe of the system and nowhere else.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Secrets(pub BTreeMap<String, String>);

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.0.keys()).finish()
    }
}

impl Secrets {
    /// Empty if it was not given.
    pub fn get(&self, name: &str) -> &str {
        self.0.get(name).map(String::as_str).unwrap_or_default()
    }

    pub fn password(password: &str) -> Self {
        Self(BTreeMap::from([("password".to_owned(), password.to_owned())]))
    }
}

/// The options that say which files of a server belong to a location.
const PLACE: [&str; 7] = ["folder", "share", "bucket", "container", "library", "site", VAULT];

/// The same, together with the settings of an encrypted folder. With other ones, the files have other names.
fn place() -> impl Iterator<Item = &'static str> {
    PLACE.into_iter().chain(VAULT_OPTIONS)
}

impl Target {
    pub fn new(provider: Provider, options: &[(&str, &str)]) -> Self {
        let options = options.iter().map(|(name, value)| ((*name).to_owned(), (*value).to_owned())).collect();
        Self { provider, options }
    }

    /// Empty if it was not given.
    pub fn get(&self, name: &str) -> &str {
        self.options.get(name).map_or("", |value| value.trim())
    }

    pub(crate) fn need(&self, name: &str) -> Result<&str> {
        match self.get(name) {
            "" => Err(Error::Address(format!("\"{name}\" is missing"))),
            value => Ok(value),
        }
    }

    /// The folder on the server that is shown, with a `/` in front and none at the end.
    pub(crate) fn folder(&self) -> String {
        format!("/{}", self.get("folder").trim_matches('/'))
    }

    /// Host and port. The address may contain the port as well.
    pub(crate) fn host(&self, usual: u16) -> Result<(String, u16)> {
        let host = self.need("host")?;
        let (host, port) = match host.rsplit_once(':') {
            // More than one colon is an address of IPv6 and not a port.
            Some((name, port)) if !name.contains(':') || name.ends_with(']') => (name, port),
            _ => (host, self.get("port")),
        };
        let port = if port.is_empty() { Ok(usual) } else { port.parse() };
        let port = port.map_err(|_| Error::Address("\"port\" is not a number".to_owned()))?;
        Ok((host.trim_matches(['[', ']']).to_owned(), port))
    }

    /// Whether the login of the other one would get to the same server in the same way. Otherwise it must not be used:
    /// whoever can change an address could read the password that way.
    pub fn may_use_login_of(&self, other: &Self) -> bool {
        let inside = |name: &str| place().any(|place| place == name) || ["fingerprint", "preset"].contains(&name);
        let mut names = self.options.keys().chain(other.options.keys()).filter(|name| !inside(name));
        // For a library of SharePoint, a person has to allow more than for the own OneDrive.
        let allowed = self.get("site").is_empty() == other.get("site").is_empty();
        self.provider == other.provider && allowed && names.all(|name| self.get(name) == other.get(name))
    }

    /// Whether both show the same files. A server with a new address still has them, but another folder has others.
    pub fn same_files(&self, other: &Self) -> bool {
        self.provider == other.provider && place().all(|name| self.get(name) == other.get(name))
    }

    /// Whether the storage may have earlier versions of a file. Some have to be told first that they should keep them.
    pub fn keeps_versions(&self) -> bool {
        match self.provider {
            Provider::S3 | Provider::Gcs => true,
            Provider::Dropbox | Provider::GoogleDrive | Provider::OneDrive => true,
            Provider::WebDav => self.get("address").contains(crate::versions::FILES),
            _ => false,
        }
    }

    /// Whether what was deleted there can come back. In an encrypted folder, the server only knows names that say nothing.
    pub fn has_trash(&self) -> bool {
        let keeps = match self.provider {
            Provider::Dropbox | Provider::GoogleDrive => true,
            Provider::WebDav => self.get("address").contains(crate::versions::FILES),
            _ => false,
        };
        keeps && self.get(VAULT).is_empty()
    }

    /// Some people write their login into the address, as in `https://anna:secret@example.ch`. It does not stay there: an
    /// address is shown, and goes into files for other computers. What has a field of its own counts more. Says whether
    /// there was one.
    pub fn take_login(&mut self, secrets: &mut Secrets) -> bool {
        let Ok(mut address) = Url::parse(self.get("address")) else { return false };
        let plain = |text: &str| percent_decode_str(text).decode_utf8_lossy().into_owned();
        let (user, password) = (plain(address.username()), plain(address.password().unwrap_or_default()));
        if user.is_empty() && password.is_empty() {
            return false;
        }
        for (all, name, value) in [(&mut self.options, "user", user), (&mut secrets.0, "password", password)] {
            if !value.is_empty() {
                all.entry(name.to_owned()).or_insert(value);
            }
        }
        let _ = address.set_password(None).and_then(|()| address.set_username(""));
        self.options.insert("address".to_owned(), address.into());
        true
    }

    /// What a person recognises the location by. Never contains a login.
    pub fn address(&self) -> String {
        let plain = |address: &str| {
            let rest = address.split_once("://").map_or(address, |(_, rest)| rest);
            let host = rest.split('/').next().unwrap_or(rest);
            host.rsplit_once('@').map_or(host, |(_, host)| host).to_owned()
        };
        match self.provider {
            Provider::WebDav | Provider::Seafile | Provider::Swift => plain(self.get("address")),
            Provider::Sftp | Provider::Ftp | Provider::Smb => plain(self.get("host")),
            Provider::S3 | Provider::Gcs => self.get("bucket").to_owned(),
            Provider::Azure => format!("{}/{}", self.get("account"), self.get("container")),
            Provider::Koofr => "koofr.net".to_owned(),
            Provider::PCloud => "pcloud.com".to_owned(),
            Provider::Dropbox => "dropbox.com".to_owned(),
            Provider::GoogleDrive => "drive.google.com".to_owned(),
            Provider::OneDrive if !self.get("site").is_empty() => plain(self.get("site")),
            Provider::OneDrive => "onedrive.com".to_owned(),
            Provider::Local => self.get("folder").to_owned(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_host_may_bring_its_port() {
        let host = |host, port| Target::new(Provider::Sftp, &[("host", host), ("port", port)]).host(22);
        assert_eq!(host("example.ch", ""), Ok(("example.ch".to_owned(), 22)));
        assert_eq!(host("example.ch:2222", ""), Ok(("example.ch".to_owned(), 2222)));
        assert_eq!(host("example.ch", "23"), Ok(("example.ch".to_owned(), 23)));
        assert_eq!(host("fd00::1", ""), Ok(("fd00::1".to_owned(), 22)));
        assert_eq!(host("[fd00::1]:2222", ""), Ok(("fd00::1".to_owned(), 2222)));
        assert!(host("example.ch", "ssh").is_err());
        assert!(host("", "").is_err());
    }

    #[test]
    fn nobody_sees_a_login() {
        let secrets = Secrets::password(&["do", "not", "show"].join(" "));
        assert_eq!(format!("{secrets:?}"), r#"["password"]"#);
        let target = Target::new(Provider::WebDav, &[("address", "https://anna:secret@cloud.example.ch/dav")]);
        assert_eq!(target.address(), "cloud.example.ch");
        let mut secrets = Secrets::default();
        let mut moved = target.clone();
        assert!(moved.take_login(&mut secrets) && !moved.take_login(&mut secrets));
        assert_eq!((moved.get("address"), moved.get("user")), ("https://cloud.example.ch/dav", "anna"));
        assert_eq!(secrets.get("password"), "secret");
        let mut typed = Target::new(Provider::WebDav, &[("address", "https://a%40b:x@example.ch/"), ("user", "ben")]);
        assert!(typed.take_login(&mut secrets));
        assert_eq!((typed.get("user"), secrets.get("password")), ("ben", "secret"));
    }
}
