//! The content of a file: the word RCLONE, a number that no other file has, and pieces of 64 KiB. Every piece is
//! encrypted and checked for itself, with the next higher number.

use bytes::{Bytes, BytesMut};
use poly1305::Poly1305;
use salsa20::{
    XSalsa20,
    cipher::{KeyIvInit, StreamCipher},
};
use subtle::ConstantTimeEq;
use zeroize::Zeroizing;

use super::keys::Key;
use crate::{
    Error, Result,
    sealed::{Shape, random},
};

const START: &[u8; 8] = b"RCLONE\0\0";
const NUMBER: usize = 24;
const PROOF: usize = 16;
pub const PIECE: usize = 64 << 10;

pub const SHAPE: Shape = Shape { header: (START.len() + NUMBER) as u64, piece: PIECE as u64, extra: PROOF as u64 };

/// What opens one single file.
pub struct FileKey {
    key: Zeroizing<[u8; 32]>,
    number: [u8; NUMBER],
}

impl FileKey {
    pub fn open(key: &Key, header: &[u8]) -> Result<Self> {
        let number = header.strip_prefix(START).and_then(|number| number.try_into().ok()).ok_or(Error::Damaged)?;
        Ok(Self { key: Zeroizing::new(*key.content()), number })
    }

    /// The cipher for the content of a piece, and what proves that nothing was changed.
    fn piece(&self, piece: u64) -> (XSalsa20, Poly1305) {
        let mut number = self.number;
        let mut more = u128::from(piece);
        // The number may already be a high one, so what is too much goes on into the next byte, and at last away.
        for byte in &mut number {
            more += u128::from(*byte);
            *byte = more as u8;
            more >>= 8;
        }
        let mut cipher = XSalsa20::new((&*self.key).into(), (&number).into());
        let mut proof = Zeroizing::new([0; 32]);
        cipher.apply_keystream(&mut *proof);
        (cipher, <Poly1305 as poly1305::universal_hash::KeyInit>::new((&*proof).into()))
    }

    /// Adds one piece to `out`, as it is on the server.
    fn seal(&self, number: u64, plain: &[u8], out: &mut Vec<u8>) {
        let (mut cipher, proof) = self.piece(number);
        let start = out.len();
        out.extend_from_slice(&[0; PROOF]);
        out.extend_from_slice(plain);
        let (tag, text) = out[start..].split_at_mut(PROOF);
        cipher.apply_keystream(text);
        tag.copy_from_slice(&proof.compute_unpadded(text));
    }

    pub fn read(&self, number: u64, mut piece: BytesMut) -> Result<Bytes> {
        if piece.len() <= PROOF {
            return Err(Error::Damaged);
        }
        let tag = piece.split_to(PROOF);
        let (mut cipher, proof) = self.piece(number);
        if !bool::from(proof.compute_unpadded(&piece).as_slice().ct_eq(&tag)) {
            return Err(Error::Damaged);
        }
        cipher.apply_keystream(&mut piece);
        Ok(piece.freeze())
    }
}

/// A whole file as it is on the server, a part at a time.
pub fn seal_all(key: &Key, plain: &[u8], write: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    seal_with(key, *random()?, plain, write)
}

fn seal_with(key: &Key, number: [u8; NUMBER], plain: &[u8], mut write: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
    let header = [START.as_slice(), &number].concat();
    write(&header)?;
    let own = FileKey::open(key, &header)?;
    let mut sealed = Vec::with_capacity(SHAPE.whole() as usize);
    for (number, piece) in plain.chunks(PIECE).enumerate() {
        sealed.clear();
        own.seal(number as u64, piece, &mut sealed);
        write(&sealed)?;
    }
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use mountli_testserver::KNOWN_PASSWORD;
    use sha2::{Digest, Sha256};

    use super::*;

    /// The second password, the size, the number of the file, and the sum of everything that version 1.76.1 of rclone
    /// wrote for it.
    const KNOWN: [(&str, usize, &str, &str); 14] = [
        (
            "",
            0,
            "ccfcb26c98cb4c88a8078450c42ca2f2619c9fa6b7619ffe",
            "625161ca47004260fdb0df9ba8f5331eaed8baa3e4dde0d4dae2a2eaf5e794d4",
        ),
        (
            "",
            1,
            "21e83b1171574c12bb116a6e5b9fde7e0b7b8afd9da0f5fb",
            "cdf2db33bb78213be437e2d2ee1061748e7ea16bbc630d034dfcdfe43f7a9a14",
        ),
        (
            "",
            5,
            "7a81d684350d526ea26d3a78d41711c6f8d5a69884292199",
            "8df675f5713c92defd07487dafcbb911dcc403c79241eb13eaef02429a4f24f5",
        ),
        (
            "",
            65535,
            "ed02e668ab5dc74e08be1d41f49a29710579057ac04454df",
            "5c5622518581cf5caf5c2ca54cc386dd91159b1a1bdb75906d42b79c0606eb88",
        ),
        (
            "",
            65536,
            "c8a0a80a52c6d87658da1c565110324d52b8be2b1079dcc9",
            "92f050bc7af69d1ff0b5334209e45233d8023a2cdc31da230b92807f3cac48cf",
        ),
        (
            "",
            65537,
            "08f81e076e804080ac38e26f1ceb3f96eab2a19ea8437b17",
            "2c6a34505c86eef71f3556b619cd2b291725f5b253f578dceb942deaab547f2e",
        ),
        (
            "",
            200000,
            "393cc6cdcb1822696b047ad11dbfcb02a88b4edcf6385e60",
            "8f6c4f0d7dd4b75509d758f3fa81dfc07267080727b274b7ed11ad494ee3fad5",
        ),
        (
            "a second one, also public: ü",
            0,
            "fedb46a88eabf1c0af57d6db5e6fa19e85584c8eff8fce60",
            "14b7d4cd015e6802322ad7d08d988304f2083d97101c824f2fe82850c45847ea",
        ),
        (
            "a second one, also public: ü",
            1,
            "d010c9da5f5b426e8a46d9f2e757667847ccc7e779f39580",
            "d9a59f7535e8aead4e1fa53000689601e0f1871dd7f0dd192e5f66cf783d2b7a",
        ),
        (
            "a second one, also public: ü",
            5,
            "0b59f9db850f6e7f3c47e5c62f317595f62cad653eacef78",
            "6f2e2e0e11c2d7b0e0b41823ce928d6f198712256aa709f30381da3e36e5aabf",
        ),
        (
            "a second one, also public: ü",
            65535,
            "d619b4dc0ed69c886af05a87b5b2f8fcf5e36bb1b0c06add",
            "52d6ca94c4eb60a5b991b9b96c31018fdfceca3886d8f0ba135d1ef5b1b945f8",
        ),
        (
            "a second one, also public: ü",
            65536,
            "9d5b7d6d53e362a69962f1c9016893652b1e11f8905a80e5",
            "ef10dc8a65e04a25b86e0dc9f84d2f6a770de806ef2a2c21b81c581bd69bb33b",
        ),
        (
            "a second one, also public: ü",
            65537,
            "4123878ffca5c25750b48ba969bb9b333256d5f4eedb5dc3",
            "0f2bc3cc38070bb59e424e31e61b24ed791ebe715abe7766f2a743d602f7bd52",
        ),
        (
            "a second one, also public: ü",
            200000,
            "565e9dc8c3a1a68bef1b5ba70d2e44941f20526e3bd99ded",
            "3edb6a1fe88d17e997fc1a25bbb636dc7fbad359234e9ba0f4a1d23d8399ae7d",
        ),
    ];

    fn bytes(text: &str) -> Vec<u8> {
        data_encoding::HEXLOWER.decode(text.as_bytes()).unwrap()
    }

    fn text(size: usize) -> Vec<u8> {
        (0..size).map(|at| (at * 31 + (at >> 8) + 7) as u8).collect()
    }

    fn sealed(key: &Key, number: [u8; NUMBER], plain: &[u8]) -> Vec<u8> {
        let mut all = Vec::new();
        let add = |part: &[u8]| {
            all.extend_from_slice(part);
            Ok(())
        };
        seal_with(key, number, plain, add).unwrap();
        all
    }

    fn opened(key: &Key, all: &[u8]) -> Result<Vec<u8>> {
        let (header, content) = all.split_at(SHAPE.header as usize);
        let own = FileKey::open(key, header)?;
        let mut plain = Vec::new();
        for (number, piece) in content.chunks(SHAPE.whole() as usize).enumerate() {
            plain.extend_from_slice(&own.read(number as u64, piece.into())?);
        }
        Ok(plain)
    }

    #[test]
    fn files_are_the_same_as_those_of_rclone() {
        for (second, size, number, sum) in KNOWN {
            let key = Key::stretch(&KNOWN_PASSWORD, second).unwrap();
            let all = sealed(&key, bytes(number).try_into().unwrap(), &text(size));
            assert_eq!(all.len() as u64, SHAPE.sealed(size as u64));
            assert_eq!(Sha256::digest(&all).as_slice(), bytes(sum), "{size}");
            assert!(opened(&key, &all).unwrap() == text(size));
        }
    }

    #[test]
    fn the_number_of_a_piece_goes_on_after_the_highest_one() {
        let key = Key::stretch(&KNOWN_PASSWORD, "").unwrap();
        let header = |number: [u8; NUMBER]| [START.as_slice(), &number].concat();
        let (mut low, mut high) = ([0; NUMBER], [0; NUMBER]);
        low[..3].fill(0xff);
        high[3] = 1;
        for (from, piece, to) in [(low, 1, high), ([0; NUMBER], 1 << 24, high), ([0xff; NUMBER], 1, [0; NUMBER])] {
            let mut out = Vec::new();
            FileKey::open(&key, &header(from)).unwrap().seal(piece, b"text", &mut out);
            let other = FileKey::open(&key, &header(to)).unwrap();
            assert_eq!(other.read(0, out.as_slice().into()).unwrap(), "text".as_bytes());
        }
    }

    #[test]
    fn every_change_is_noticed() {
        let key = Key::stretch(&KNOWN_PASSWORD, "").unwrap();
        let all = sealed(&key, [5; NUMBER], &text(PIECE + 100));
        let whole = SHAPE.whole() as usize;
        for at in [0, 7, 8, 31, 32, 47, 48, 32 + whole - 1, 32 + whole, 32 + whole + 16, all.len() - 1] {
            let mut bad = all.clone();
            bad[at] ^= 1;
            assert_eq!(opened(&key, &bad), Err(Error::Damaged), "{at}");
        }
        for size in [all.len() - 1, 32 + whole + 16, 32 + whole - 1, 33] {
            assert_eq!(opened(&key, &all[..size]), Err(Error::Damaged), "{size}");
        }
        let other = Key::stretch(&KNOWN_PASSWORD, "x").unwrap();
        assert_eq!(opened(&other, &all), Err(Error::Damaged));
        let swapped = [&all[..32], &all[32 + whole..], &all[32..32 + whole]].concat();
        assert_eq!(opened(&key, &swapped), Err(Error::Damaged));
    }
}
