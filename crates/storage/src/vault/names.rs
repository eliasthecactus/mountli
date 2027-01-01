//! Names and folders. A name on the server depends on the folder that it is in, and no folder is inside another one
//! there: each has its own place that follows from its id.

use aes_siv::{KeyInit, siv::Aes256Siv};
use data_encoding::{BASE32, BASE64URL};
use sha1::{Digest, Sha1};
use zeroize::Zeroizing;

use super::keys::Key;

/// The end of every name on the server, and of a name that is too long for it.
pub const NORMAL: &str = ".c9r";
pub const SHORT: &str = ".c9s";

pub struct Names(Zeroizing<[u8; 64]>);

impl Names {
    pub fn new(key: &Key) -> Self {
        let mut both = Zeroizing::new([0; 64]);
        both[..32].copy_from_slice(key.proves());
        both[32..].copy_from_slice(key.encrypts());
        Self(both)
    }

    fn cipher(&self) -> Aes256Siv {
        Aes256Siv::new((&*self.0).into())
    }

    /// Where the content of the folder with this id is.
    pub fn place(&self, id: &str) -> String {
        // Without a limit for the length, this cannot fail.
        let sealed = self.cipher().encrypt([[0; 0]; 0], id.as_bytes()).unwrap_or_default();
        let hash = BASE32.encode(&Sha1::digest(sealed));
        format!("/d/{}/{}", &hash[..2], &hash[2..])
    }

    /// The name on the server for this name in this folder, however long it is.
    pub fn seal(&self, id: &str, name: &str) -> String {
        let sealed = self.cipher().encrypt([id.as_bytes()], name.as_bytes()).unwrap_or_default();
        format!("{}{NORMAL}", BASE64URL.encode(&sealed))
    }

    /// `None` if it is no name of this folder.
    pub fn open(&self, id: &str, sealed: &str) -> Option<String> {
        let sealed = BASE64URL.decode(sealed.strip_suffix(NORMAL)?.as_bytes()).ok()?;
        let name = self.cipher().decrypt([id.as_bytes()], &sealed).ok()?;
        String::from_utf8(name).ok()
    }
}

/// What stands in for a name that is too long.
pub fn shorten(sealed: &str) -> String {
    format!("{}{SHORT}", BASE64URL.encode(&Sha1::digest(sealed)))
}

#[cfg(test)]
mod tests {
    use data_encoding::HEXLOWER_PERMISSIVE as HEX;

    use super::*;

    fn hex(text: &str) -> Vec<u8> {
        HEX.decode(text.replace(' ', "").as_bytes()).unwrap()
    }

    /// RFC 5297, appendix A, which uses the shorter key.
    #[test]
    fn names_are_sealed_as_published() {
        let key = "fffefdfc fbfaf9f8 f7f6f5f4 f3f2f1f0 f0f1f2f3 f4f5f6f7 f8f9fafb fcfdfeff";
        let mut cipher = aes_siv::siv::Aes128Siv::new_from_slice(&hex(key)).unwrap();
        let about = hex("10111213 14151617 18191a1b 1c1d1e1f 20212223 24252627");
        let sealed = cipher.encrypt([about], &hex("11223344 55667788 99aabbcc ddee")).unwrap();
        assert_eq!(sealed, hex("85632d07 c6e8f37f 950acd32 0a2ecc93 40c02b96 90c4dc04 daef7f6a fe5c"));

        let key = "7f7e7d7c 7b7a7978 77767574 73727170 40414243 44454647 48494a4b 4c4d4e4f";
        let mut cipher = aes_siv::siv::Aes128Siv::new_from_slice(&hex(key)).unwrap();
        let about = [
            hex("00112233 44556677 8899aabb ccddeeff deaddada deaddada ffeeddcc bbaa9988 77665544 33221100"),
            hex("10203040 50607080 90a0"),
            hex("09f91102 9d74e35b d84156c5 635688c0"),
        ];
        let text = hex(concat!(
            "74686973 20697320 736f6d65 20706c61 696e7465 78742074 ",
            "6f20656e 63727970 74207573 696e6720 5349562d 414553"
        ));
        let wanted = hex(concat!(
            "7bdb6e3b 432667eb 06f4d14b ff2fbd0f cb900f2f ddbe4043 ",
            "26601965 c889bf17 dba77ceb 094fa663 b7a3f748 ba8af829 ea64ad54 4a272e9c 485b62a3 fd5c0d"
        ));
        assert_eq!(cipher.encrypt(&about, &text).unwrap(), wanted);
        assert_eq!(cipher.decrypt(&about, &wanted).unwrap(), text);
    }

    #[test]
    fn a_name_belongs_to_its_folder() {
        let names = Names::new(&Key::random().unwrap());
        for name in ["a", "Grüsse aus Zürich.txt", "日本語 🏔️.txt", &"long ".repeat(60)] {
            let sealed = names.seal("", name);
            assert_eq!(names.open("", &sealed).as_deref(), Some(name));
            assert_eq!(names.open("another folder", &sealed), None);
            assert_eq!(names.open("", &format!("A{sealed}")), None);
            assert_ne!(names.seal("another folder", name), sealed);
        }
        assert_eq!(names.open("", "dirid.c9r"), None);
        assert_eq!(names.open("", "readme.txt"), None);
    }

    #[test]
    fn a_folder_has_its_own_place() {
        let names = Names::new(&Key::from([0; 64]));
        let place = names.place("");
        assert_eq!((place.len(), &place[..3], &place[5..6]), (36, "/d/", "/"));
        assert_ne!(place, names.place("another folder"));
    }
}
