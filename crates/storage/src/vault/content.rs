//! The content of a file: a header with the key of this one file, then pieces of 32 KiB that are each encrypted and
//! checked for themselves. So any part can be read without the rest.

use std::ops::Range;

use aes::Aes256;
use aes_gcm::{AeadInOut, Aes256Gcm, KeyInit, Tag};
use bytes::{Bytes, BytesMut};
use ctr::cipher::{KeyIvInit, StreamCipher};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use zeroize::Zeroizing;

use super::{keys::Key, random};
use crate::{Error, Result};

type Ctr = ctr::Ctr128BE<Aes256>;

/// The plain size of every piece but the last.
pub const PIECE: u64 = 32 << 10;
/// In the header in front of the key: bytes that were meant for something that never came.
const UNUSED: [u8; 8] = [0xff; 8];

const MOST_NONCE: usize = 16;

/// The two ways in which a vault can be encrypted. New ones use the first, old ones were upgraded from the second.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Combo {
    Gcm,
    CtrMac,
}

impl Combo {
    fn nonce(self) -> usize {
        match self {
            Self::Gcm => 12,
            Self::CtrMac => 16,
        }
    }

    fn proof(self) -> usize {
        match self {
            Self::Gcm => 16,
            Self::CtrMac => 32,
        }
    }

    pub fn header(self) -> u64 {
        (self.nonce() + UNUSED.len() + 32 + self.proof()) as u64
    }

    /// The size of a whole piece on the server.
    pub fn piece(self) -> u64 {
        PIECE + (self.nonce() + self.proof()) as u64
    }

    /// The size of a file, from its size on the server. `None` if no file has such a size.
    pub fn plain(self, size: u64) -> Option<u64> {
        let content = size.checked_sub(self.header())?;
        let (whole, rest) = (content / self.piece(), content % self.piece());
        let rest = if rest == 0 { 0 } else { rest.checked_sub(self.piece() - PIECE).filter(|rest| *rest > 0)? };
        Some(whole * PIECE + rest)
    }

    /// The size on the server of a file with this size.
    pub fn sealed(self, size: u64) -> u64 {
        let rest = size % PIECE;
        let rest = if rest == 0 { 0 } else { rest + self.piece() - PIECE };
        self.header() + size / PIECE * self.piece() + rest
    }

    /// Where these pieces are on the server, in a file with this size.
    pub fn range(self, pieces: Range<u64>, size: u64) -> Range<u64> {
        let start = self.header() + pieces.start * self.piece();
        start..(self.header() + pieces.end * self.piece()).min(self.sealed(size))
    }
}

/// The key of one single file. Everything that somebody changes gets a new one.
pub struct FileKey {
    nonce: Vec<u8>,
    cipher: Cipher,
}

enum Cipher {
    Gcm(Box<Aes256Gcm>),
    CtrMac(Zeroizing<[u8; 32]>, Hmac<Sha256>),
}

fn here() -> Error {
    Error::Here("the content cannot be encrypted".to_owned())
}

fn proof(key: &Key) -> Result<Hmac<Sha256>> {
    <Hmac<Sha256> as KeyInit>::new_from_slice(key.proves()).map_err(|_| here())
}

impl FileKey {
    /// With the header that belongs at the start of the file.
    pub fn new(key: &Key, combo: Combo) -> Result<(Self, Vec<u8>)> {
        let nonce = random::<MOST_NONCE>()?[..combo.nonce()].to_vec();
        Self::with(key, combo, nonce, &*random()?)
    }

    fn with(key: &Key, combo: Combo, nonce: Vec<u8>, own: &[u8; 32]) -> Result<(Self, Vec<u8>)> {
        let mut secret = Zeroizing::new([UNUSED.as_slice(), own].concat());
        let tag = match combo {
            Combo::Gcm => {
                let cipher = Aes256Gcm::new_from_slice(key.encrypts()).map_err(|_| here())?;
                let iv = nonce.as_slice().try_into().map_err(|_| here())?;
                cipher.encrypt_inout_detached(&iv, &[], secret.as_mut_slice().into()).map_err(|_| here())?.to_vec()
            }
            Combo::CtrMac => {
                Ctr::new_from_slices(key.encrypts(), &nonce).map_err(|_| here())?.apply_keystream(&mut secret);
                proof(key)?.chain_update(&nonce).chain_update(&*secret).finalize().into_bytes().to_vec()
            }
        };
        let header = [nonce.as_slice(), &secret, &tag].concat();
        Ok((Self { nonce, cipher: Cipher::new(key, combo, own)? }, header))
    }

    pub fn open(key: &Key, combo: Combo, header: &[u8]) -> Result<Self> {
        if header.len() as u64 != combo.header() {
            return Err(Error::Damaged);
        }
        let (nonce, rest) = header.split_at(combo.nonce());
        let (secret, tag) = rest.split_at(UNUSED.len() + 32);
        let mut secret = Zeroizing::new(secret.to_vec());
        match combo {
            Combo::Gcm => {
                let cipher = Aes256Gcm::new_from_slice(key.encrypts()).map_err(|_| here())?;
                let iv = nonce.try_into().map_err(|_| Error::Damaged)?;
                let tag: &Tag = tag.try_into().map_err(|_| Error::Damaged)?;
                cipher
                    .decrypt_inout_detached(&iv, &[], secret.as_mut_slice().into(), tag)
                    .map_err(|_| Error::Damaged)?;
            }
            Combo::CtrMac => {
                let proof = proof(key)?.chain_update(nonce).chain_update(&*secret);
                proof.verify_slice(tag).map_err(|_| Error::Damaged)?;
                Ctr::new_from_slices(key.encrypts(), nonce).map_err(|_| here())?.apply_keystream(&mut secret);
            }
        }
        let own = Zeroizing::new(<[u8; 32]>::try_from(&secret[UNUSED.len()..]).map_err(|_| Error::Damaged)?);
        Ok(Self { nonce: nonce.to_vec(), cipher: Cipher::new(key, combo, &own)? })
    }

    /// Adds one piece to `out`, as it is on the server.
    pub fn seal(&self, number: u64, plain: &[u8], out: &mut Vec<u8>) -> Result<()> {
        self.seal_with(number, &random::<MOST_NONCE>()?[..self.nonce.len()], plain, out)
    }

    fn seal_with(&self, number: u64, nonce: &[u8], plain: &[u8], out: &mut Vec<u8>) -> Result<()> {
        out.extend_from_slice(nonce);
        let start = out.len();
        out.extend_from_slice(plain);
        let text = &mut out[start..];
        let number = number.to_be_bytes();
        let tag = match &self.cipher {
            Cipher::Gcm(cipher) => {
                let (iv, about) = (nonce.try_into().map_err(|_| here())?, [number.as_slice(), &self.nonce].concat());
                cipher.encrypt_inout_detached(&iv, &about, text.into()).map_err(|_| here())?.to_vec()
            }
            Cipher::CtrMac(key, proof) => {
                Ctr::new_from_slices(key.as_ref(), nonce).map_err(|_| here())?.apply_keystream(text);
                let proof = proof.clone().chain_update(&self.nonce).chain_update(number);
                proof.chain_update(nonce).chain_update(text).finalize().into_bytes().to_vec()
            }
        };
        out.extend_from_slice(&tag);
        Ok(())
    }

    /// The plain content of one piece, or an error if anything in it is not as it was written.
    pub fn read(&self, number: u64, mut piece: BytesMut) -> Result<Bytes> {
        let number = number.to_be_bytes();
        let mut nonce = piece.split_to(self.nonce.len().min(piece.len()));
        let combo = if matches!(self.cipher, Cipher::Gcm(_)) { Combo::Gcm } else { Combo::CtrMac };
        let tag = piece.split_off(piece.len().checked_sub(combo.proof()).ok_or(Error::Damaged)?);
        match &self.cipher {
            Cipher::Gcm(cipher) => {
                let iv = (&*nonce).try_into().map_err(|_| Error::Damaged)?;
                let tag: &Tag = (&*tag).try_into().map_err(|_| Error::Damaged)?;
                let about = [number.as_slice(), &self.nonce].concat();
                let answer = cipher.decrypt_inout_detached(&iv, &about, piece.as_mut().into(), tag);
                answer.map_err(|_| Error::Damaged)?;
            }
            Cipher::CtrMac(key, proof) => {
                let proof = proof.clone().chain_update(&self.nonce).chain_update(number);
                let proof = proof.chain_update(&nonce).chain_update(&piece);
                proof.verify_slice(&tag).map_err(|_| Error::Damaged)?;
                let cipher = Ctr::new_from_slices(key.as_ref(), &nonce);
                cipher.map_err(|_| Error::Damaged)?.apply_keystream(&mut piece);
            }
        }
        nonce.clear();
        Ok(piece.freeze())
    }
}

impl Cipher {
    fn new(key: &Key, combo: Combo, own: &[u8; 32]) -> Result<Self> {
        Ok(match combo {
            Combo::Gcm => Self::Gcm(Box::new(Aes256Gcm::new_from_slice(own).map_err(|_| here())?)),
            Combo::CtrMac => Self::CtrMac(Zeroizing::new(*own), proof(key)?),
        })
    }
}

/// A whole file as it is on the server, a part at a time.
pub fn seal_all(key: &Key, combo: Combo, plain: &[u8], mut write: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let (own, header) = FileKey::new(key, combo)?;
    write(&header)?;
    let mut sealed = Vec::with_capacity(combo.piece() as usize);
    for (number, piece) in plain.chunks(PIECE as usize).enumerate() {
        sealed.clear();
        own.seal(number as u64, piece, &mut sealed)?;
        write(&sealed)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use data_encoding::BASE64;

    use super::{
        super::{sample_bytes as sample, sample_key},
        *,
    };

    const BOTH: [Combo; 2] = [Combo::Gcm, Combo::CtrMac];

    fn base64(text: &str) -> Vec<u8> {
        BASE64.decode(text.as_bytes()).unwrap()
    }

    fn read_all(key: &Key, combo: Combo, sealed: &[u8]) -> Result<Vec<u8>> {
        let header = combo.header() as usize;
        let own = FileKey::open(key, combo, sealed.get(..header).ok_or(Error::Damaged)?)?;
        let mut plain = Vec::new();
        for (number, piece) in sealed[header..].chunks(combo.piece() as usize).enumerate() {
            plain.extend_from_slice(&own.read(number as u64, piece.into())?);
        }
        Ok(plain)
    }

    /// The values are from the tests of cryptolib for SIV_GCM.
    #[test]
    fn files_are_sealed_like_in_cryptolib() {
        let key = sample_key();
        let own: [u8; 32] = sample("file key").try_into().unwrap();
        let (_, header) = FileKey::with(&key, Combo::Gcm, sample("nonce"), &own).unwrap();
        let wanted = "AAAAAAAAAAAAAAAAMVi/wrKflJEHTsXTuvOdGHJgA8o3pip00aL1jnUGNY7dSrEoTUrhey+maVG6P0F2RBmZR74SjU0=";
        assert_eq!(header, base64(wanted));

        let own: [u8; 32] = sample("other file key").try_into().unwrap();
        let (own, mut file) = FileKey::with(&key, Combo::Gcm, sample("other nonce"), &own).unwrap();
        own.seal_with(0, &sample("other nonce"), b"hello world", &mut file).unwrap();
        let wanted = concat!(
            "VVVVVVVVVVVVVVVVC+/OFHHE8UvKYTOPlrMO5rCRLAI7/zk8Hjoisja03+yi9ugeeMz1evZhxDExrawl93vf9DKQPx5V",
            "VVVVVVVVVVVVVVVSxe6Nf7RO8orsVTzHAmXlNSy1oJpDrg9coV0="
        );
        assert_eq!(BASE64.encode(&file), wanted);
        assert_eq!(read_all(&key, Combo::Gcm, &file).unwrap(), b"hello world");
    }

    /// The same for SIV_CTRMAC.
    #[test]
    fn older_files_are_sealed_like_in_cryptolib() {
        let key = sample_key();
        let own: [u8; 32] = sample("file key").try_into().unwrap();
        let (own, header) = FileKey::with(&key, Combo::CtrMac, sample("older nonce"), &own).unwrap();
        let wanted = concat!(
            "AAAAAAAAAAAAAAAAAAAAACNqP4ddv3Z2rUiiFJKEIIdTD4r7x0U2ualjtPHEy3OLzqdAPU1ga24VjC86+zlHN49BfMdz",
            "vHF3f9EE0LSnRLSsu6ps3IRcJg=="
        );
        assert_eq!(BASE64.encode(&header), wanted);
        let mut piece = Vec::new();
        own.seal_with(0, &sample("older nonce"), b"hello world", &mut piece).unwrap();
        let wanted = "AAAAAAAAAAAAAAAAAAAAALTwrBTNYP7m3yTGKlhka9WPvX1Lpn5EYfVxlyX1ISgRXtdRnivM7r6F3Og=";
        assert_eq!(BASE64.encode(&piece), wanted);
        assert_eq!(own.read(0, piece.as_slice().into()).unwrap(), b"hello world".as_slice());
    }

    #[test]
    fn a_size_follows_from_the_other() {
        for combo in BOTH {
            let extra = combo.piece() - PIECE;
            for size in [0, 1, 100, PIECE - 1, PIECE, PIECE + 1, 2 * PIECE, 5 << 30] {
                assert_eq!(combo.plain(combo.sealed(size)), Some(size));
            }
            assert_eq!(combo.sealed(0), combo.header());
            for size in [0, combo.header() - 1, combo.header() + 1, combo.header() + extra] {
                assert_eq!(combo.plain(size), None, "{combo:?} {size}");
            }
            assert_eq!(combo.plain(combo.header() + combo.piece() + extra), None);
        }
    }

    #[test]
    fn every_change_is_noticed() {
        let key = Key::random().unwrap();
        let plain: Vec<u8> = (0..70_000_u32).map(|at| at as u8).collect();
        for combo in BOTH {
            let mut sealed = Vec::new();
            seal_all(&key, combo, &plain, |part| {
                sealed.extend_from_slice(part);
                Ok(())
            })
            .unwrap();
            assert_eq!(sealed.len() as u64, combo.sealed(70_000));
            assert!(read_all(&key, combo, &sealed).unwrap() == plain);
            let (header, piece) = (combo.header() as usize, combo.piece() as usize);
            for at in [0, 20, header - 1, header, header + 40, header + piece - 1, header + piece, sealed.len() - 1] {
                let mut bad = sealed.clone();
                bad[at] ^= 1;
                assert_eq!(read_all(&key, combo, &bad), Err(Error::Damaged), "{combo:?} {at}");
            }
            // Two pieces of the same file that changed their places, and a piece that lost its end.
            let mut bad = sealed.clone();
            let (one, two) = bad[header..].split_at_mut(piece);
            one.swap_with_slice(&mut two[..piece]);
            assert_eq!(read_all(&key, combo, &bad), Err(Error::Damaged));
            assert_eq!(read_all(&key, combo, &sealed[..sealed.len() - 1]), Err(Error::Damaged));
            assert_eq!(read_all(&key, combo, &sealed[..header + 5]), Err(Error::Damaged));
            assert_eq!(read_all(&Key::random().unwrap(), combo, &sealed), Err(Error::Damaged));
        }
    }
}
