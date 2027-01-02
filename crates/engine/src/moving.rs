//! All locations in one file, for another computer. The logins are only in it if a person wants that, and then they are
//! encrypted with a password.

use std::{collections::BTreeMap, fmt::Display};

use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{
    KeyInit, XChaCha20Poly1305,
    aead::{Aead, Payload},
};
use mountli_storage::{Provider, Secrets, Target};
use serde::{Deserialize, Serialize};

use crate::{Error, Result, store::Saved, vault::Key};

/// Goes up when an older Mountli would misunderstand the file.
const FORMAT: u32 = 1;
const SALT: usize = 16;
const NONCE: usize = 24;
/// Nobody can try out many passwords if each of them needs this much memory, in KB.
const MEMORY: u32 = 64 * 1024;
const ROUNDS: u32 = 3;
/// Shorter passwords can be tried out nevertheless.
pub const SHORTEST: usize = 10;

#[derive(Serialize, Deserialize)]
pub struct File {
    mountli: u32,
    pub locations: Vec<Place>,
    /// In the order of the locations, as hexadecimal digits: salt, nonce, and the encrypted logins.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    logins: Option<String>,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub name: String,
    pub provider: Provider,
    pub options: BTreeMap<String, String>,
    #[serde(default)]
    pub read_only: bool,
    pub limit: u64,
    #[serde(default)]
    pub never: Vec<String>,
    #[serde(default)]
    pub everything: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub save_money: bool,
}

impl From<Saved> for Place {
    fn from(saved: Saved) -> Self {
        let Saved {
            name, target: Target { provider, options }, read_only, limit, never, everything, save_money, ..
        } = saved;
        Self { name, provider, options, read_only, limit, never, everything, save_money }
    }
}

fn broken(error: &dyn Display) -> Error {
    Error::System(error.to_string())
}

fn key(password: &str, salt: &[u8]) -> Result<Key> {
    let params = Params::new(MEMORY, ROUNDS, 1, Some(32)).map_err(|error| broken(&error))?;
    let mut key = Key::default();
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    argon.hash_password_into(password.as_bytes(), salt, &mut key).map_err(|error| broken(&error))?;
    Ok(key)
}

/// What nobody may change without the password: an address that somebody has put there would get the login.
fn sign(locations: &[Place]) -> Result<Vec<u8>> {
    serde_json::to_vec(locations).map_err(|error| broken(&error))
}

/// `logins` are the password and the secrets of every location.
pub fn write(locations: Vec<Place>, logins: Option<(&str, Vec<Secrets>)>) -> Result<String> {
    let logins = logins.map(|(password, secrets)| {
        if password.chars().count() < SHORTEST {
            return Err(Error::ShortPassword);
        }
        let mut start = [0; SALT + NONCE];
        getrandom::fill(&mut start).map_err(|error| broken(&error))?;
        let (salt, nonce) = start.split_at(SALT);
        let plain = serde_json::to_vec(&secrets).map_err(|error| broken(&error))?;
        let nonce: [u8; NONCE] = nonce.try_into().map_err(|error| broken(&error))?;
        let sealed = XChaCha20Poly1305::new(&key(password, salt)?.into())
            .encrypt(&nonce.into(), Payload { msg: &plain, aad: &sign(&locations)? })
            .map_err(|error| broken(&error))?;
        Ok([&start[..], &sealed].concat().iter().map(|byte| format!("{byte:02x}")).collect())
    });
    let file = File { mountli: FORMAT, locations, logins: logins.transpose()? };
    serde_json::to_string_pretty(&file).map_err(|error| broken(&error))
}

/// Every location with its secrets, which are empty if there are none in the file.
pub fn read(text: &str, password: Option<&str>) -> Result<Vec<(Place, Secrets)>> {
    #[derive(Deserialize)]
    struct Start {
        mountli: u32,
    }
    let start: Start = serde_json::from_str(text).map_err(|_| Error::NoMountliFile)?;
    if start.mountli > FORMAT {
        return Err(Error::NewerFile);
    }
    let file: File = serde_json::from_str(text).map_err(|_| Error::NoMountliFile)?;
    let secrets = match &file.logins {
        None => file.locations.iter().map(|_| Secrets::default()).collect(),
        Some(logins) => open(logins, password.ok_or(Error::FilePassword { wrong: false })?, &file.locations)?,
    };
    if secrets.len() != file.locations.len() {
        return Err(Error::NoMountliFile);
    }
    Ok(file.locations.into_iter().zip(secrets).collect())
}

fn open(logins: &str, password: &str, locations: &[Place]) -> Result<Vec<Secrets>> {
    let digit = |sign: u8| (sign as char).to_digit(16).map(|digit| digit as u8);
    let bytes = logins.as_bytes().chunks(2).map(|pair| match pair {
        [high, low] => Some(digit(*high)? << 4 | digit(*low)?),
        _ => None,
    });
    let bytes: Vec<u8> = bytes.collect::<Option<_>>().ok_or(Error::NoMountliFile)?;
    let (start, sealed) = bytes.split_at_checked(SALT + NONCE).ok_or(Error::NoMountliFile)?;
    let (salt, nonce) = start.split_at(SALT);
    let nonce: [u8; NONCE] = nonce.try_into().map_err(|_| Error::NoMountliFile)?;
    let plain = XChaCha20Poly1305::new(&key(password, salt)?.into())
        .decrypt(&nonce.into(), Payload { msg: sealed, aad: &sign(locations)? })
        .map_err(|_| Error::FilePassword { wrong: true })?;
    serde_json::from_slice(&plain).map_err(|_| Error::NoMountliFile)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(address: &str) -> Place {
        Place {
            name: "Cloud".to_owned(),
            provider: Provider::WebDav,
            options: [("address".to_owned(), address.to_owned())].into(),
            read_only: false,
            limit: 1,
            never: vec!["*.tmp".to_owned()],
            everything: false,
            save_money: false,
        }
    }

    fn secrets() -> Secrets {
        Secrets([("password".to_owned(), "invented".to_owned())].into())
    }

    #[test]
    fn logins_only_come_out_with_the_password_and_for_the_same_server() {
        let places = || vec![place("https://cloud.example.ch")];
        let password = mountli_testserver::password();
        let (password, other) = (password.as_str(), format!("{password}x"));
        let text = write(places(), Some((password, vec![secrets()]))).unwrap();
        assert!(!text.contains("invented"));
        assert_eq!(read(&text, Some(password)).unwrap(), [(place("https://cloud.example.ch"), secrets())]);
        let code = |text: &str, password| read(text, password).unwrap_err().code();
        assert_eq!(code(&text, None), "file-password");
        assert_eq!(code(&text, Some(&other)), "file-password-wrong");
        // The login must not go to a server that somebody else has written into the file.
        assert_eq!(code(&text.replace("cloud.example", "evil.example"), Some(password)), "file-password-wrong");
        assert_eq!(write(places(), Some((&password[..5], vec![secrets()]))).unwrap_err().code(), "file-password-short");

        let plain = write(places(), None).unwrap();
        assert_eq!(read(&plain, None).unwrap(), [(place("https://cloud.example.ch"), Secrets::default())]);
        assert_eq!(code("[General]", None), "file-unknown");
        assert_eq!(code("{}", None), "file-unknown");
        assert_eq!(code(r#"{ "mountli": 2, "places": [] }"#, None), "file-newer");
    }
}
