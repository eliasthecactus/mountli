//! The key of a vault, and the two files around it: `masterkey.cryptomator` keeps it behind the password, and
//! `vault.cryptomator` says how everything else is encrypted, signed with that key.

use aes::Aes256;
use aes_kw::{AesKw, KeyInit};
use data_encoding::{BASE64, BASE64URL_NOPAD};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Sha256, Sha384, Sha512};
use unicode_normalization::UnicodeNormalization;
use zeroize::Zeroizing;

use super::{content::Combo, random};
use crate::{Error, Result};

/// Where the key must be. Everything else, such as Cryptomator Hub, needs more than a password.
const KEPT: &str = "masterkeyfile:masterkey.cryptomator";
/// The only format that is in use today.
const FORMAT: u32 = 8;
/// What Cryptomator chooses for a new vault: 2 to the power of this, and blocks of this size.
const COST: u8 = 15;
const BLOCK: u32 = 8;
/// A file on the server must not decide that this device runs out of memory. Cryptomator has the same limits.
const MOST_COST: u32 = 1 << 20;
const MOST_BLOCK: u32 = 64;
const MOST_MEMORY: u64 = 1 << 30;
/// The longest name on the server before it is shortened, and the values that make sense.
const LONGEST: usize = 220;
const SHORTEST: usize = 36;

/// 32 bytes that encrypt, then 32 bytes that prove that nothing was changed.
pub struct Key(Zeroizing<[u8; 64]>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub combo: Combo,
    /// Longer names on the server are replaced by a short one.
    pub longest: usize,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Locked {
    version: u32,
    scrypt_salt: String,
    scrypt_cost_param: u32,
    scrypt_block_size: u32,
    primary_master_key: String,
    hmac_master_key: String,
    version_mac: String,
}

#[derive(Deserialize)]
struct Header {
    kid: String,
    alg: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Claims {
    format: u32,
    cipher_combo: String,
    shortening_threshold: usize,
}

fn unusable(why: &str) -> Error {
    Error::Vault(why.to_owned())
}

/// The key that the password stands for. Takes a moment and some memory on purpose.
fn stretch(password: &str, salt: &[u8], cost: u8, block: u32) -> Result<Zeroizing<[u8; 32]>> {
    // The same letter can be written in two ways. Cryptomator always takes the short one.
    let password = Zeroizing::new(password.nfc().collect::<String>());
    let params = scrypt::Params::new(cost, block, 1).map_err(|_| unusable("its master key file is not valid"))?;
    let mut key = Zeroizing::new([0; 32]);
    scrypt::scrypt(password.as_bytes(), salt, &params, key.as_mut()).map_err(|error| Error::Here(error.to_string()))?;
    Ok(key)
}

impl Key {
    pub fn random() -> Result<Self> {
        Ok(Self(random()?))
    }

    #[cfg(test)]
    pub fn from(key: [u8; 64]) -> Self {
        Self(Zeroizing::new(key))
    }

    /// Of a key that another process has written down. If it belongs to another vault, the password is asked for again.
    pub fn read(text: &str) -> Result<Self> {
        let key = BASE64.decode(text.as_bytes()).map(Zeroizing::new).map_err(|_| Error::Password)?;
        Ok(Self(Zeroizing::new(key.as_slice().try_into().map_err(|_| Error::Password)?)))
    }

    pub fn written(&self) -> String {
        BASE64.encode(self.0.as_ref())
    }

    pub fn encrypts(&self) -> &[u8] {
        &self.0[..32]
    }

    pub fn proves(&self) -> &[u8] {
        &self.0[32..]
    }

    /// Opens `masterkey.cryptomator`.
    pub fn unlock(file: &[u8], password: &str) -> Result<Self> {
        let invalid = || unusable("its master key file is not valid");
        let file: Locked = serde_json::from_slice(file).map_err(|_| invalid())?;
        let (cost, block) = (file.scrypt_cost_param, file.scrypt_block_size);
        if !cost.is_power_of_two() || !(2..=MOST_COST).contains(&cost) || !(1..=MOST_BLOCK).contains(&block) {
            return Err(invalid());
        }
        // Only now, because the product of any two numbers may be too big to calculate.
        if u64::from(cost) * u64::from(block) * 128 > MOST_MEMORY {
            return Err(invalid());
        }
        let decode = |text: &str| BASE64.decode(text.as_bytes()).map_err(|_| invalid());
        let (one, two) = (decode(&file.primary_master_key)?, decode(&file.hmac_master_key)?);
        if one.len() != 40 || two.len() != 40 {
            return Err(invalid());
        }
        let wrap = wrap(&*stretch(password, &decode(&file.scrypt_salt)?, cost.trailing_zeros() as u8, block)?)?;
        let mut key = Zeroizing::new([0; 64]);
        let (encrypts, proves) = key.split_at_mut(32);
        wrap.unwrap_key(&one, encrypts).map_err(|_| Error::Password)?;
        wrap.unwrap_key(&two, proves).map_err(|_| Error::Password)?;
        Ok(Self(key))
    }

    /// The content of a new `masterkey.cryptomator`.
    pub fn lock(&self, password: &str) -> Result<Vec<u8>> {
        self.lock_with(password, &*random::<8>()?, COST, BLOCK, 999)
    }

    fn lock_with(&self, password: &str, salt: &[u8], cost: u8, block: u32, version: u32) -> Result<Vec<u8>> {
        let wrap = wrap(&*stretch(password, salt, cost, block)?)?;
        let here = |_| Error::Here("the key of the encrypted folder cannot be locked".to_owned());
        let (mut one, mut two) = ([0; 40], [0; 40]);
        wrap.wrap_key(self.encrypts(), &mut one).map_err(here)?;
        wrap.wrap_key(self.proves(), &mut two).map_err(here)?;
        let file = Locked {
            version,
            scrypt_salt: BASE64.encode(salt),
            scrypt_cost_param: 1 << cost,
            scrypt_block_size: block,
            primary_master_key: BASE64.encode(&one),
            hmac_master_key: BASE64.encode(&two),
            version_mac: BASE64.encode(&sign::<Hmac<Sha256>>(self.proves(), &version.to_be_bytes())?),
        };
        serde_json::to_vec_pretty(&file).map_err(|error| Error::Here(error.to_string()))
    }

    /// Whether `vault.cryptomator` belongs to this key.
    pub fn signed(&self, token: &[u8]) -> Result<bool> {
        let Token { header, signed, signature, .. } = Token::read(token)?;
        match header.alg.as_str() {
            "HS256" => Ok(proven::<Hmac<Sha256>>(self.0.as_ref(), signed, &signature)),
            "HS384" => Ok(proven::<Hmac<Sha384>>(self.0.as_ref(), signed, &signature)),
            "HS512" => Ok(proven::<Hmac<Sha512>>(self.0.as_ref(), signed, &signature)),
            _ => Err(unusable("its settings are signed in an unknown way")),
        }
    }

    /// Checks who wrote `vault.cryptomator` before anything in it is believed.
    pub fn config(&self, token: &[u8]) -> Result<Config> {
        if !self.signed(token)? {
            return Err(unusable("its settings do not belong to its key"));
        }
        let Token { payload, .. } = Token::read(token)?;
        let claims: Claims = serde_json::from_slice(&payload).map_err(|_| unusable("its settings are not complete"))?;
        if claims.format != FORMAT {
            return Err(unusable("it has another format than the current one. Cryptomator can upgrade it"));
        }
        let combo = match claims.cipher_combo.as_str() {
            "SIV_GCM" => Combo::Gcm,
            "SIV_CTRMAC" => Combo::CtrMac,
            _ => return Err(unusable("it is encrypted in an unknown way")),
        };
        if claims.shortening_threshold < SHORTEST {
            return Err(unusable("its settings are not valid"));
        }
        Ok(Config { combo, longest: claims.shortening_threshold })
    }

    /// The content of a new `vault.cryptomator`.
    pub fn token(&self, id: &str) -> Result<String> {
        let header = json!({ "kid": KEPT, "typ": "JWT", "alg": "HS256" });
        let claims = json!({ "jti": id, "format": FORMAT, "cipherCombo": "SIV_GCM", "shorteningThreshold": LONGEST });
        let encode = |value: serde_json::Value| BASE64URL_NOPAD.encode(value.to_string().as_bytes());
        let signed = format!("{}.{}", encode(header), encode(claims));
        let signature = sign::<Hmac<Sha256>>(self.0.as_ref(), signed.as_bytes())?;
        Ok(format!("{signed}.{}", BASE64URL_NOPAD.encode(&signature)))
    }
}

/// Whether a password is all that `vault.cryptomator` asks for. The signature can only be checked after that.
pub fn needs_only_a_password(token: &[u8]) -> Result<()> {
    match Token::read(token)?.header.kid.as_str() {
        KEPT => Ok(()),
        kid if kid.starts_with("hub") => Err(unusable("it belongs to Cryptomator Hub, which Mountli does not know")),
        _ => Err(unusable("its key is not in the usual place")),
    }
}

/// The parts of a signed text, before anybody knows who wrote it.
struct Token<'a> {
    header: Header,
    signed: &'a [u8],
    payload: Vec<u8>,
    signature: Vec<u8>,
}

impl<'a> Token<'a> {
    fn read(token: &'a [u8]) -> Result<Self> {
        let invalid = || unusable("its settings cannot be read");
        let text = std::str::from_utf8(token).map_err(|_| invalid())?.trim();
        let (signed, signature) = text.rsplit_once('.').ok_or_else(invalid)?;
        let (header, payload) = signed.split_once('.').ok_or_else(invalid)?;
        let decode = |part: &str| BASE64URL_NOPAD.decode(part.as_bytes()).map_err(|_| invalid());
        let header = serde_json::from_slice(&decode(header)?).map_err(|_| invalid())?;
        Ok(Self { header, signed: signed.as_bytes(), payload: decode(payload)?, signature: decode(signature)? })
    }
}

fn wrap(key: &[u8]) -> Result<AesKw<Aes256>> {
    AesKw::new_from_slice(key).map_err(|error| Error::Here(error.to_string()))
}

fn sign<M: Mac + hmac::KeyInit>(key: &[u8], text: &[u8]) -> Result<Vec<u8>> {
    let mac = <M as hmac::KeyInit>::new_from_slice(key).map_err(|error| Error::Here(error.to_string()))?;
    Ok(mac.chain_update(text).finalize().into_bytes().to_vec())
}

fn proven<M: Mac + hmac::KeyInit>(key: &[u8], text: &[u8], signature: &[u8]) -> bool {
    let mac = <M as hmac::KeyInit>::new_from_slice(key);
    mac.is_ok_and(|mac| mac.chain_update(text).verify_slice(signature).is_ok())
}

#[cfg(test)]
mod tests {
    use data_encoding::HEXLOWER_PERMISSIVE as HEX;

    use super::{
        super::{sample, sample_bytes, sample_key},
        *,
    };

    fn hex(text: &str) -> Vec<u8> {
        HEX.decode(text.replace([' ', '\n'], "").as_bytes()).unwrap()
    }

    /// RFC 7914, section 12.
    #[test]
    fn scrypt_as_published() {
        let wanted = "fdbabe1c9d3472007856e7190d01e9fe7c6ad7cbc8237830e77376634b3731622eaf30d92e22a3886ff109279d9830da";
        let mut found = [0; 48];
        let params = scrypt::Params::new(10, 8, 16).unwrap();
        scrypt::scrypt(b"password", b"NaCl", &params, &mut found).unwrap();
        assert_eq!(found.to_vec(), hex(wanted));
        let wanted = "7023bdcb3afd7348461c06cd81fd38eb fda8fbba904f8e3ea9b543f6545da1f2";
        let mut found = [0; 32];
        let params = scrypt::Params::new(14, 8, 1).unwrap();
        scrypt::scrypt(b"pleaseletmein", b"SodiumChloride", &params, &mut found).unwrap();
        assert_eq!(found.to_vec(), hex(wanted));
    }

    /// RFC 3394, section 4.6.
    #[test]
    fn keys_are_wrapped_as_published() {
        let wrap = wrap(&hex("000102030405060708090A0B0C0D0E0F101112131415161718191A1B1C1D1E1F")).unwrap();
        let key = hex("00112233445566778899AABBCCDDEEFF000102030405060708090A0B0C0D0E0F");
        let mut wrapped = [0; 40];
        wrap.wrap_key(&key, &mut wrapped).unwrap();
        let wanted = "28C9F404C4B810F4CBCCB35CFB87F8263F5786E2D80ED326CBC7F0E71A99F43BFB988B9B7A02DD21";
        assert_eq!(wrapped.to_vec(), hex(wanted));
        let mut back = [0; 32];
        wrap.unwrap_key(&wrapped, &mut back).unwrap();
        assert_eq!(back.to_vec(), key);
        wrapped[7] ^= 1;
        assert!(wrap.unwrap_key(&wrapped, &mut back).is_err());
    }

    /// The values are from `MasterkeyFileAccessTest` of cryptolib.
    #[test]
    fn the_master_key_file_is_the_one_of_cryptolib() {
        let file = sample_key().lock_with(&sample("password"), &sample_bytes("salt"), 1, 8, 3).unwrap();
        let read: serde_json::Value = serde_json::from_slice(&file).unwrap();
        let wrapped = "mM+qoQ+o0qvPTiDAZYt+flaC3WbpNAx1sTXaUzxwpy0M9Ctj6Tih/Q==";
        let wanted = json!({
            "version": 3,
            "scryptSalt": "AAAAAAAAAAA=",
            "scryptCostParam": 2,
            "scryptBlockSize": 8,
            "primaryMasterKey": wrapped,
            "hmacMasterKey": wrapped,
            "versionMac": "iUmRRHITuyJsJbVNqGNw+82YQ4A3Rma7j/y1v0DCVLA=",
        });
        assert_eq!(read, wanted);
        assert!(*Key::unlock(&file, &sample("password")).unwrap().0 == *sample_key().0);
        assert_eq!(Key::unlock(&file, &sample("wrong password")).err(), Some(Error::Password));
    }

    #[test]
    fn a_password_opens_what_it_locked() {
        let key = Key::random().unwrap();
        let file = key.lock(&sample("composed")).unwrap();
        assert!(*key.0 == *Key::unlock(&file, &sample("decomposed")).unwrap().0);
        assert_eq!(Key::unlock(&file, &sample("without accent")).err(), Some(Error::Password));
        assert_eq!(Key::unlock(&file, &sample("password")[..0]).err(), Some(Error::Password));
    }

    #[test]
    fn a_master_key_file_cannot_ask_for_all_memory() {
        let file = sample_key().lock_with(&sample("password"), &sample_bytes("salt"), 1, 8, 3).unwrap();
        let mut file: serde_json::Value = serde_json::from_slice(&file).unwrap();
        // The last ones are so big that not even their product can be calculated.
        let bad: [(u32, u32); 8] =
            [(1 << 21, 8), (3, 8), (0, 8), (2, 65), (2, 0), (1 << 20, 64), (u32::MAX, u32::MAX), (1 << 31, u32::MAX)];
        for (cost, block) in bad {
            file["scryptCostParam"] = cost.into();
            file["scryptBlockSize"] = block.into();
            let answer = Key::unlock(file.to_string().as_bytes(), &sample("password"));
            assert!(matches!(answer.err(), Some(Error::Vault(_))), "{cost} {block}");
        }
        assert!(matches!(Key::unlock(b"{}", &sample("password")).err(), Some(Error::Vault(_))));
    }

    /// Changes one part of a token and signs it again with the same key.
    fn signed(key: &Key, header: serde_json::Value, claims: serde_json::Value) -> String {
        let encode = |value: serde_json::Value| BASE64URL_NOPAD.encode(value.to_string().as_bytes());
        let text = format!("{}.{}", encode(header), encode(claims));
        let signature = sign::<Hmac<Sha256>>(key.0.as_ref(), text.as_bytes()).unwrap();
        format!("{text}.{}", BASE64URL_NOPAD.encode(&signature))
    }

    #[test]
    fn only_settings_with_the_right_signature_count() {
        let key = Key::random().unwrap();
        let token = key.token("an id").unwrap();
        assert_eq!(key.config(token.as_bytes()), Ok(Config { combo: Combo::Gcm, longest: 220 }));
        assert_eq!(needs_only_a_password(token.as_bytes()), Ok(()));
        assert!(Key::random().unwrap().config(token.as_bytes()).is_err());

        let header = json!({ "kid": KEPT, "alg": "HS256" });
        let claims = json!({ "format": 8, "cipherCombo": "SIV_CTRMAC", "shorteningThreshold": 100 });
        let good = signed(&key, header.clone(), claims.clone());
        assert_eq!(key.config(good.as_bytes()), Ok(Config { combo: Combo::CtrMac, longest: 100 }));
        // The signature of somebody else, and none at all.
        let (text, _) = good.rsplit_once('.').unwrap();
        assert!(key.config(format!("{text}.").as_bytes()).is_err());
        assert!(key.config(text.as_bytes()).is_err());
        let none = signed(&key, json!({ "kid": KEPT, "alg": "none" }), claims.clone());
        assert!(key.config(none.as_bytes()).is_err());
        for (name, value) in [("format", json!(7)), ("cipherCombo", json!("SIV_X")), ("shorteningThreshold", json!(5))]
        {
            let mut claims = claims.clone();
            claims[name] = value;
            let answer = key.config(signed(&key, header.clone(), claims).as_bytes());
            assert!(matches!(answer, Err(Error::Vault(_))), "{name}");
        }
        for kid in ["hub+https://hub.example.ch/api/vaults/1", "masterkeyfile:other.cryptomator"] {
            let token = signed(&key, json!({ "kid": kid, "alg": "HS256" }), claims.clone());
            assert!(matches!(needs_only_a_password(token.as_bytes()), Err(Error::Vault(_))));
        }
    }

    /// The tokens of `VaultConfigTest` in cryptofs, for its key of 64 bytes, in all three ways to sign.
    #[test]
    fn the_signatures_of_cryptofs_are_right() {
        let signatures = [
            ("HS256", "V7pqSXX1tBRgmntL1sXovnhNR4Z1_7z3Jzrq7NMqPO8"),
            ("HS384", "rx03sCVAyrCmT6halPaFU46lu-DOd03iwDgvdw362hfgJj782q6xPXjAxdKeVKxG"),
            ("HS512", "fzkVI34Ou3z7RaFarS9VPCaA0NX9z7My14gAISTXJGKGNSID7xEcoaY56SBdWbU7Ta17KhxcHhbXffxk3Mzing"),
        ];
        let claims = concat!(
            r#"{"format":8,"shorteningThreshold":220,"#,
            r#""jti":"f4b29f3a-47d6-469f-964c-f4c2daee8eb6","cipherCombo":"SIV_CTRMAC"}"#
        );
        for (alg, signature) in signatures {
            let header = format!(r#"{{"kid":"TEST_KEY","typ":"JWT","alg":"{alg}"}}"#);
            let encode = |text: &str| BASE64URL_NOPAD.encode(text.as_bytes());
            let token = format!("{}.{}.{signature}", encode(&header), encode(claims));
            let wanted = Config { combo: Combo::CtrMac, longest: 220 };
            assert_eq!(Key::from([0x55; 64]).config(token.as_bytes()), Ok(wanted), "{alg}");
            for at in [0, 1, 2, 3, 10, 20, 30, 63] {
                let mut key = [0x55; 64];
                key[at] = 0x77;
                assert!(Key::from(key).config(token.as_bytes()).is_err(), "{alg} {at}");
            }
        }
    }
}
