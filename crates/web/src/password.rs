//! The password of the web client. Only a slow hash of it is stored, next to the locations.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use argon2::{
    Argon2,
    password_hash::{PasswordHasher, PasswordVerifier, phc::PasswordHash},
};
use serde::{Deserialize, Serialize};

/// Shorter ones are found by trying, however slow the hash is.
pub const SHORTEST: usize = 12;
/// Longer than any password, and short enough that nobody can keep the computer busy with it.
pub const LONGEST: usize = 1_000;

#[derive(Serialize, Deserialize)]
struct Stored {
    password: String,
}

fn place(data: &Path) -> PathBuf {
    data.join("web.json")
}

fn other(error: impl ToString) -> io::Error {
    io::Error::other(error.to_string())
}

/// From now on, this one opens the web client, also if it is running.
pub fn set(data: &Path, password: &str) -> io::Result<()> {
    let length = password.chars().count();
    if length < SHORTEST {
        return Err(other(format!("The password needs at least {SHORTEST} characters. This one has {length}.")));
    }
    if password.len() > LONGEST {
        return Err(other("The password is far too long."));
    }
    let hash = Argon2::default().hash_password(password.as_bytes()).map_err(other)?.to_string();
    fs::create_dir_all(data)?;
    let new = data.join("web.json.new");
    let mut options = fs::File::options();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    io::Write::write_all(&mut options.open(&new)?, &serde_json::to_vec(&Stored { password: hash })?)?;
    fs::rename(new, place(data))
}

pub fn exists(data: &Path) -> bool {
    place(data).is_file()
}

/// Another time means another password.
pub fn since(data: &Path) -> Option<SystemTime> {
    place(data).metadata().and_then(|about| about.modified()).ok()
}

/// Takes a while on purpose, so this belongs on a thread of its own.
pub fn fits(data: &Path, password: &str) -> io::Result<bool> {
    let stored: Stored = serde_json::from_slice(&fs::read(place(data))?)?;
    let hash = PasswordHash::new(&stored.password).map_err(other)?;
    Ok(password.len() <= LONGEST && Argon2::default().verify_password(password.as_bytes(), &hash).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_password_fits_and_nobody_can_read_it() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!exists(dir.path()));
        let (right, next) = (crate::random().unwrap(), crate::random().unwrap());
        assert!(set(dir.path(), &right[..SHORTEST - 1]).is_err());
        assert!(!exists(dir.path()));
        set(dir.path(), &right).unwrap();
        assert!(fits(dir.path(), &right).unwrap());
        for wrong in [&right[..0], &right[1..], &right.to_uppercase(), &right.repeat(100)] {
            assert!(!fits(dir.path(), wrong).unwrap());
        }
        let stored = fs::read_to_string(place(dir.path())).unwrap();
        assert!(stored.contains("$argon2id$") && !stored.contains(&right));
        set(dir.path(), &next).unwrap();
        assert!(!fits(dir.path(), &right).unwrap());
    }
}
