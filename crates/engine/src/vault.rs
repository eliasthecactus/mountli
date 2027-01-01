//! All logins of this device in one encrypted file.
//!
//! The file starts with `MNTL`, the number of the format and a nonce. The rest is encrypted with XChaCha20-Poly1305,
//! which also notices every change to it. The key is somewhere else: in the safe of the system.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, Payload},
};
use mountli_storage::Secrets;

use crate::{Error, Result};

pub type Key = [u8; 32];

/// The place for the one key that opens the vault.
pub trait Safe: Send + Sync {
    /// Nothing if there is no key yet. An error if the safe is closed.
    fn get(&self) -> std::result::Result<Option<Key>, String>;
    fn set(&self, key: &Key) -> std::result::Result<(), String>;
}

/// The key next to the vault, readable only for this user. For servers, where nobody is there to open a safe.
pub struct KeyFile(pub PathBuf);

impl Safe for KeyFile {
    fn get(&self) -> std::result::Result<Option<Key>, String> {
        match fs::read(&self.0) {
            Ok(bytes) => bytes.try_into().map(Some).map_err(|_| "the file with the key is damaged".to_owned()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error.to_string()),
        }
    }

    fn set(&self, key: &Key) -> std::result::Result<(), String> {
        write(&self.0, key).map_err(|error| error.to_string())
    }
}

const START: &[u8] = b"MNTL\x01";
const NONCE: usize = 24;

pub struct Vault {
    path: Option<PathBuf>,
    safe: Box<dyn Safe>,
    /// Empty until somebody needs a login, because asking the safe can show a question of the system.
    open: Option<(Key, BTreeMap<String, Secrets>)>,
}

impl Vault {
    pub fn new(dir: &Path, safe: Box<dyn Safe>) -> Self {
        Self { path: Some(dir.join("logins.vault")), safe, open: None }
    }

    /// For examples and tests.
    pub fn in_memory() -> Self {
        struct Nowhere;
        impl Safe for Nowhere {
            fn get(&self) -> std::result::Result<Option<Key>, String> {
                Ok(None)
            }
            fn set(&self, _: &Key) -> std::result::Result<(), String> {
                Ok(())
            }
        }
        Self { path: None, safe: Box::new(Nowhere), open: None }
    }

    fn open(&mut self) -> Result<&mut (Key, BTreeMap<String, Secrets>)> {
        if self.open.is_none() {
            let sealed = match self.path.as_ref().map(fs::read) {
                None => None,
                Some(Ok(bytes)) => Some(bytes),
                Some(Err(error)) if error.kind() == io::ErrorKind::NotFound => None,
                Some(Err(error)) => return Err(Error::Vault(error.to_string())),
            };
            self.open = Some(match (self.safe.get().map_err(Error::Vault)?, sealed) {
                (Some(key), Some(sealed)) => (key, unseal(&key, &sealed)?),
                (Some(key), None) => (key, BTreeMap::new()),
                (None, None) => {
                    let mut key = [0; 32];
                    getrandom::fill(&mut key).map_err(|error| Error::Vault(error.to_string()))?;
                    self.safe.set(&key).map_err(Error::Vault)?;
                    (key, BTreeMap::new())
                }
                // A new key would make the old logins unreadable for ever, so this needs a person.
                (None, Some(_)) => {
                    return Err(Error::Vault("the key is not in the safe of this system any more".to_owned()));
                }
            });
        }
        self.open.as_mut().ok_or_else(|| Error::Vault("closed".to_owned()))
    }

    pub fn get(&mut self, id: &str) -> Result<Secrets> {
        Ok(self.open()?.1.get(id).cloned().unwrap_or_default())
    }

    /// Without secrets, the entry disappears.
    pub fn set(&mut self, id: &str, secrets: Option<Secrets>) -> Result<()> {
        let path = self.path.clone();
        let (key, logins) = self.open()?;
        let mut changed = logins.clone();
        match secrets {
            Some(secrets) => drop(changed.insert(id.to_owned(), secrets)),
            None => drop(changed.remove(id)),
        }
        if let Some(path) = path {
            write(&path, &seal(key, &changed)?).map_err(|error| Error::Vault(error.to_string()))?;
        }
        *logins = changed;
        Ok(())
    }
}

fn seal(key: &Key, logins: &BTreeMap<String, Secrets>) -> Result<Vec<u8>> {
    let broken = |error: &dyn std::fmt::Display| Error::Vault(error.to_string());
    let plain = serde_json::to_vec(logins).map_err(|error| broken(&error))?;
    let mut nonce = [0; NONCE];
    getrandom::fill(&mut nonce).map_err(|error| broken(&error))?;
    let sealed = XChaCha20Poly1305::new(key.into())
        .encrypt(&nonce.into(), Payload { msg: &plain, aad: START })
        .map_err(|error| broken(&error))?;
    Ok([START, &nonce, &sealed].concat())
}

fn unseal(key: &Key, bytes: &[u8]) -> Result<BTreeMap<String, Secrets>> {
    let damaged = || Error::Vault("the file with the logins is damaged, or belongs to another key".to_owned());
    let (nonce, sealed) =
        bytes.strip_prefix(START).and_then(|rest| rest.split_at_checked(NONCE)).ok_or_else(damaged)?;
    let nonce: [u8; NONCE] = nonce.try_into().map_err(|_| damaged())?;
    let plain = XChaCha20Poly1305::new(key.into())
        .decrypt(&nonce.into(), Payload { msg: sealed, aad: START })
        .map_err(|_| damaged())?;
    serde_json::from_slice(&plain).map_err(|_| damaged())
}

/// All or nothing, and readable only for this user.
fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(&new)?;
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn password() -> Secrets {
        Secrets::password(&["correct", "horse"].join(" "))
    }

    fn vault(dir: &Path) -> Vault {
        Vault::new(dir, Box::new(KeyFile(dir.join("vault.key"))))
    }

    #[test]
    fn logins_survive_a_restart_and_are_not_readable() {
        let dir = tempfile::tempdir().unwrap();
        vault(dir.path()).set("cloud", Some(password())).unwrap();
        let bytes = fs::read(dir.path().join("logins.vault")).unwrap();
        for word in ["correct horse", "cloud", "password"] {
            assert!(!bytes.windows(word.len()).any(|part| part == word.as_bytes()), "{word}");
        }
        assert_eq!(vault(dir.path()).get("cloud").unwrap().get("password"), "correct horse");
        vault(dir.path()).set("cloud", None).unwrap();
        assert_eq!(vault(dir.path()).get("cloud").unwrap(), Secrets::default());
    }

    #[test]
    fn a_damaged_vault_is_noticed_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        vault(dir.path()).set("cloud", Some(password())).unwrap();
        let path = dir.path().join("logins.vault");
        let good = fs::read(&path).unwrap();
        for place in [0, 4, 10, good.len() - 1] {
            let mut bad = good.clone();
            bad[place] ^= 1;
            fs::write(&path, &bad).unwrap();
            assert!(matches!(vault(dir.path()).get("cloud"), Err(Error::Vault(_))));
            assert!(vault(dir.path()).set("cloud", None).is_err());
            assert_eq!(fs::read(&path).unwrap(), bad);
        }
    }

    #[test]
    fn a_lost_key_does_not_become_a_new_one() {
        let dir = tempfile::tempdir().unwrap();
        vault(dir.path()).set("cloud", Some(password())).unwrap();
        fs::remove_file(dir.path().join("vault.key")).unwrap();
        assert!(vault(dir.path()).get("cloud").is_err());
        assert!(!dir.path().join("vault.key").exists());
    }

    #[cfg(unix)]
    #[test]
    fn nobody_else_can_read_the_files() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        vault(dir.path()).set("cloud", Some(password())).unwrap();
        for name in ["logins.vault", "vault.key"] {
            assert_eq!(fs::metadata(dir.path().join(name)).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}
