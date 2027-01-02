//! What the two passwords stand for. Nothing in the folder proves that they are right.

use data_encoding::BASE64;
use zeroize::Zeroizing;

use crate::{Error, Result};

/// What rclone uses if there is no second password. The same for everybody.
const SALT: [u8; 16] = [0xa8, 0x0d, 0xf4, 0x3a, 0x8f, 0xbd, 0x03, 0x08, 0xa7, 0xca, 0xb8, 0x3e, 0x58, 0x1f, 0x86, 0xb1];
/// 2 to the power of this, and blocks of this size. That takes 16 MB for a moment.
const COST: u8 = 14;
const BLOCK: u32 = 8;

/// 32 bytes for the content, 32 bytes for the names, and 16 bytes that are mixed into every name.
pub struct Key(Zeroizing<[u8; 80]>);

impl Key {
    /// Both passwords exactly as they were typed, like rclone does it.
    pub fn stretch(password: &str, second: &str) -> Result<Self> {
        let here = |error: &dyn std::fmt::Display| Error::Here(error.to_string());
        let params = scrypt::Params::new(COST, BLOCK, 1).map_err(|error| here(&error))?;
        let salt = if second.is_empty() { SALT.as_slice() } else { second.as_bytes() };
        let mut key = Zeroizing::new([0; 80]);
        scrypt::scrypt(password.as_bytes(), salt, &params, key.as_mut()).map_err(|error| here(&error))?;
        Ok(Self(key))
    }

    /// Of a key that another process has written down.
    pub fn read(text: &str) -> Result<Self> {
        let key = BASE64.decode(text.as_bytes()).map(Zeroizing::new).map_err(|_| Error::Password)?;
        Ok(Self(Zeroizing::new(key.as_slice().try_into().map_err(|_| Error::Password)?)))
    }

    pub fn written(&self) -> String {
        BASE64.encode(self.0.as_ref())
    }

    pub fn content(&self) -> &[u8; 32] {
        self.part(0)
    }

    pub fn names(&self) -> &[u8; 32] {
        self.part(32)
    }

    pub fn tweak(&self) -> &[u8; 16] {
        self.part(64)
    }

    fn part<const SIZE: usize>(&self, start: usize) -> &[u8; SIZE] {
        self.0[start..].first_chunk().unwrap_or(&[0; SIZE])
    }
}
