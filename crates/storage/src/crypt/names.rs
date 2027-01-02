//! Names. Each one is encrypted for itself and does not depend on the folder that it is in, so the folders on the
//! server are the same as the ones that a person sees.

use aes::{
    Aes256, Block,
    cipher::{BlockCipherDecrypt, BlockCipherEncrypt, KeyInit},
};
use data_encoding::{BASE32_DNSSEC, BASE64URL_NOPAD, Encoding};

use super::keys::Key;
use crate::{Error, Result, Target};

const BLOCK: usize = 16;
/// rclone has the same limit, and no server allows a name of this length.
const LONGEST: usize = 2048;
/// Most servers allow no more bytes than this.
const ROOM: usize = 255;
/// A time at the end of a name, as some storages use it for their earlier versions: -v2001-02-03-040506-123
const TIME: &str = "-v0000-00-00-000000-000";

/// The settings of rclone. They are not in the folder, so a person has to know them.
#[derive(Debug, Clone)]
pub enum Way {
    Sealed {
        signs: Signs,
        /// Folders as well, and not only files.
        folders: bool,
    },
    /// Everybody can read the names. Files have this at the end.
    Plain { end: String },
}

/// How a sealed name is written.
#[derive(Debug, Clone)]
pub enum Signs {
    Letters(Encoding),
    /// What rclone calls obfuscated: every sign becomes another one of its kind. That hides a name from a quick look and
    /// from nobody else, and it keeps the length.
    Turned,
}

/// What a name on the server is.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    Name(String),
    /// The password fits, but this name leads nowhere: rclone would write it in another way, or it is no valid name.
    Odd,
    /// It looks like an encrypted name, and this password does not open it.
    Locked,
    /// Nobody gets such a name by encrypting anything.
    Foreign,
}

pub struct Names {
    cipher: Aes256,
    tweak: u128,
    /// How much further every sign is turned.
    turn: u32,
    way: Way,
}

fn unusable(why: &str) -> Error {
    Error::Vault(why.to_owned())
}

impl Way {
    pub fn of(target: &Target) -> Result<Self> {
        let turned = match target.get("vaultNames") {
            "" | "standard" => false,
            "obfuscate" => true,
            "off" => {
                let end = match target.get("vaultSuffix") {
                    "" => ".bin".to_owned(),
                    none if none.eq_ignore_ascii_case("none") => String::new(),
                    end if end.starts_with('.') => end.to_owned(),
                    end => format!(".{end}"),
                };
                if end.contains(['/', '\0']) {
                    return Err(unusable("no file can have this at the end of its name"));
                }
                return Ok(Self::Plain { end });
            }
            _ => return Err(unusable("Mountli does not know this way to encrypt names")),
        };
        let letters = match target.get("vaultEncoding") {
            "" | "base32" => BASE32_DNSSEC,
            "base64" => BASE64URL_NOPAD,
            "base32768" => return Err(unusable("its names are written in base32768, which Mountli cannot read")),
            _ => return Err(unusable("Mountli does not know this way to write encrypted names")),
        };
        let folders = match target.get("vaultFolders") {
            "" | "on" => true,
            "off" => false,
            _ => return Err(unusable("\"vaultFolders\" has to be on or off")),
        };
        let signs = if turned { Signs::Turned } else { Signs::Letters(letters) };
        Ok(Self::Sealed { signs, folders })
    }
}

impl Names {
    pub fn new(key: &Key, way: Way) -> Self {
        let turn = key.names().iter().copied().map(u32::from).sum();
        Self { cipher: Aes256::new(key.names().into()), tweak: u128::from_le_bytes(*key.tweak()), turn, way }
    }

    /// Whether a name can show that the password is right. Turned ones look right with many others as well.
    pub fn prove(&self, folder: bool) -> bool {
        matches!(self.way, Way::Sealed { signs: Signs::Letters(_), folders } if folders || !folder)
    }

    /// The path on the server.
    pub fn path(&self, path: &str, folder: bool) -> String {
        let path = path.trim_matches('/');
        let last = path.matches('/').count();
        let names = path.split('/').filter(|name| !name.is_empty()).enumerate();
        let sealed: Vec<_> = names.map(|(at, name)| self.seal(name, folder || at < last)).collect();
        format!("/{}", sealed.join("/"))
    }

    pub fn seal(&self, name: &str, folder: bool) -> String {
        match &self.way {
            Way::Plain { .. } if folder => name.to_owned(),
            Way::Plain { end } => format!("{name}{end}"),
            Way::Sealed { folders: false, .. } if folder => name.to_owned(),
            Way::Sealed { signs, .. } => match time_of(name).filter(|_| !folder) {
                // rclone leaves such a time as it is, and does not find the file otherwise.
                Some((name, time)) => {
                    let sealed = self.seal_one(signs, &name);
                    let (stem, end) = parts(&sealed);
                    format!("{stem}{time}{end}")
                }
                None => self.seal_one(signs, name),
            },
        }
    }

    fn seal_one(&self, signs: &Signs, name: &str) -> String {
        if name.is_empty() {
            return String::new();
        }
        let Signs::Letters(letters) = signs else {
            let number = sum(name);
            let turned = name.chars().flat_map(|sign| match turn(sign, number + self.turn, false) {
                Some(turned) => [Some(turned), None],
                None => [Some(QUOTE), Some(sign)],
            });
            return format!("{number}.{}", turned.flatten().collect::<String>());
        };
        let missing = BLOCK - name.len() % BLOCK;
        let mut text = name.as_bytes().to_vec();
        text.resize(name.len() + missing, missing as u8);
        self.mix(&mut text, |cipher, block| cipher.encrypt_block(block));
        letters.encode(&text)
    }

    pub fn open(&self, sealed: &str, folder: bool) -> Found {
        let found = match &self.way {
            Way::Plain { .. } if folder => Found::Name(sealed.to_owned()),
            Way::Plain { end } => match sealed.strip_suffix(end.as_str()).filter(|name| !name.is_empty()) {
                Some(name) => Found::Name(name.to_owned()),
                None => Found::Foreign,
            },
            Way::Sealed { folders: false, .. } if folder => Found::Name(sealed.to_owned()),
            Way::Sealed { signs, .. } => match time_of(sealed).filter(|_| !folder) {
                Some((name, time)) => match self.open_one(signs, &name) {
                    Found::Name(name) => {
                        let (stem, end) = parts(&name);
                        Found::Name(format!("{stem}{time}{end}"))
                    }
                    other => other,
                },
                None if sealed.is_empty() => Found::Foreign,
                None => self.open_one(signs, sealed),
            },
        };
        match found {
            Found::Name(name) if !valid(&name) || self.seal(&name, folder) != sealed => Found::Odd,
            found => found,
        }
    }

    fn open_one(&self, signs: &Signs, sealed: &str) -> Found {
        if sealed.is_empty() {
            return Found::Name(String::new());
        }
        let Signs::Letters(letters) = signs else { return self.turn_back(sealed) };
        let Ok(mut text) = letters.decode(sealed.as_bytes()) else { return Found::Foreign };
        if text.is_empty() || !text.len().is_multiple_of(BLOCK) || text.len() > LONGEST {
            return Found::Foreign;
        }
        self.mix(&mut text, |cipher, block| cipher.decrypt_block(block));
        let missing = text.last().map_or(0, |last| usize::from(*last));
        if !(1..=BLOCK).contains(&missing) || !text.ends_with(&vec![missing as u8; missing]) {
            return Found::Locked;
        }
        text.truncate(text.len() - missing);
        // With a wrong password, one of 256 names gets this far. Almost none of those is a text.
        String::from_utf8(text).map_or(Found::Locked, Found::Name)
    }

    fn turn_back(&self, sealed: &str) -> Found {
        let Some((number, turned)) = sealed.split_once('.') else { return Found::Foreign };
        let Some(number) = number.parse::<u32>().ok().filter(|number| *number < 256) else { return Found::Foreign };
        let (mut name, mut signs) = (String::new(), turned.chars());
        while let Some(sign) = signs.next() {
            let Some(sign) = turn(sign, number + self.turn, true).or_else(|| signs.next()) else {
                return Found::Foreign;
            };
            name.push(sign);
        }
        // rclone does not look at this. It is also how a wrong password shows, most of the time.
        if sum(&name) == number { Found::Name(name) } else { Found::Locked }
    }

    /// EME of Halevi and Rogaway: every bit of the result depends on every bit of the name. Both directions are the
    /// same, apart from the cipher.
    fn mix(&self, text: &mut [u8], cipher: impl Fn(&Aes256, &mut Block)) {
        let run = |value: u128| {
            let mut block = Block::from(value.to_le_bytes());
            cipher(&self.cipher, &mut block);
            u128::from_le_bytes(block.into())
        };
        let mut blocks: Vec<u128> = text.as_chunks().0.iter().map(|block| u128::from_le_bytes(*block)).collect();
        let mut zero = Block::default();
        self.cipher.encrypt_block(&mut zero);
        let mask = double(u128::from_le_bytes(zero.into()));
        let masks = || std::iter::successors(Some(mask), |mask| Some(double(*mask)));
        for (block, mask) in blocks.iter_mut().zip(masks()) {
            *block = run(*block ^ mask);
        }
        let sum = blocks.iter().fold(self.tweak, |sum, block| sum ^ block);
        let middle = run(sum);
        let (mut mask, mut first) = (sum ^ middle, middle ^ self.tweak);
        for block in blocks.iter_mut().skip(1) {
            mask = double(mask);
            *block ^= mask;
            first ^= *block;
        }
        if let Some(block) = blocks.first_mut() {
            *block = first;
        }
        for (block, mask) in blocks.iter_mut().zip(masks()) {
            *block = run(*block) ^ mask;
        }
        for (bytes, block) in text.as_chunks_mut().0.iter_mut().zip(blocks) {
            *bytes = block.to_le_bytes();
        }
    }

    /// Says so if a new name is too long. The server would only refuse it with words that help nobody.
    pub fn fits(&self, name: &str, folder: bool) -> Result<()> {
        let Way::Sealed { signs, .. } = &self.way else { return Ok(()) };
        let sealed = self.seal(name, folder);
        if sealed == name || sealed.len() <= ROOM {
            return Ok(());
        }
        let most = match signs {
            Signs::Letters(letters) => {
                (1..).take_while(|blocks| letters.encode_len(blocks * BLOCK) <= ROOM).count() * BLOCK - 1
            }
            Signs::Turned => ROOM - "255.".len(),
        };
        let why = format!("in this encrypted folder, a name has room for {most} letters. Accents and emoji need more");
        Err(Error::Refused(why))
    }
}

/// Stands in front of a sign that stays, and of itself.
const QUOTE: char = '!';

/// The number in front of a turned name.
fn sum(name: &str) -> u32 {
    name.chars().fold(0, |sum, sign| (sum + u32::from(sign)) % 256)
}

/// Another sign of the same kind, or nothing if this one needs a [`QUOTE`]. Everything else stays what it is.
fn turn(sign: char, by: u32, back: bool) -> Option<char> {
    let code = u32::from(sign);
    // The first one of its kind, how many there are, and how far each of them goes.
    let (first, many, far) = match sign {
        QUOTE => return None,
        '0'..='9' => (u32::from('0'), 10, by % 9 + 1),
        'A'..='Z' | 'a'..='z' => (0, 52, by % 25 + 1),
        '\u{a0}'..='\u{ff}' => (0xa0, 96, by % 95 + 1),
        '\u{100}'.. => (code - code % 256, 256, by % 127 + 1),
        _ => return Some(sign),
    };
    let place = match sign {
        'A'..='Z' => code - u32::from('A'),
        'a'..='z' => code - u32::from('a') + 26,
        _ => code - first,
    };
    let new = (place + if back { many - far } else { far }) % many;
    char::from_u32(match (first, new) {
        (0, ..26) => u32::from('A') + new,
        (0, _) => u32::from('a') + new - 26,
        _ => first + new,
    })
}

/// Twice as much, in the field that EME calculates in.
fn double(value: u128) -> u128 {
    (value << 1) ^ ((value >> 127) * 135)
}

/// Everything else would be another path, or none.
fn valid(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

/// The name without its ending, and the ending with its dot. A name that starts with its only dot has none.
fn parts(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    }
}

/// The time in a name like `report-v2001-02-03-040506-123.txt`, and the name without it.
fn time_of(name: &str) -> Option<(String, &str)> {
    let (stem, end) = parts(name);
    let (stem, time) = stem.split_at_checked(stem.len().checked_sub(TIME.len())?)?;
    let alike = |(found, wanted): (u8, u8)| if wanted == b'0' { found.is_ascii_digit() } else { found == wanted };
    if !time.bytes().zip(TIME.bytes()).all(alike) {
        return None;
    }
    let number = |range: std::ops::Range<usize>| time[range].parse::<u32>().unwrap_or(u32::MAX);
    let (year, month, day) = (number(2..6), number(7..9), number(10..12));
    let leap = year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => 0,
    };
    let valid = (1..=days).contains(&day) && number(13..15) < 24 && number(15..17) < 60 && number(17..19) < 60;
    valid.then(|| (format!("{stem}{end}"), time))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use mountli_testserver::{KNOWN_PASSWORD, password};

    use super::*;
    use crate::Provider;

    const SECOND: &str = "a second one, also public: ü";

    fn names(password: &str, second: &str, options: &[(&str, &str)]) -> Names {
        let way = Way::of(&Target::new(Provider::WebDav, options)).unwrap();
        Names::new(&Key::stretch(password, second).unwrap(), way)
    }

    /// What `rclone cryptdecode --reverse` of version 1.76.1 makes of a name: with one password, with two of them, and
    /// with two of them in base64.
    const KNOWN: [(&str, [&str; 3]); 11] = [
        ("a", ["npt5rrgkf9ppb9qs34n36nuns8", "eihjdcd0rsm07nh0millfdst74", "dKM2saDfLAPeILSrV7edOQ"]),
        (
            "Grüsse aus Zürich.txt",
            [
                "td4ao7bfla1eai5dnf0ptqhlof1uhi3i6pi91om6icooni24vdh0",
                "73e65mhca9mf5idga4etq7gdimmdpumhle93b9tegi8or2cagp20",
                "ONxi2ixSbPLJsFEd3R4Nlazc-tGrkjWnroSRjYmKhkQ",
            ],
        ),
        ("Gru\u{308}sse.txt", ["dq43n211cbj2dibuhv3vk96jsg", "qhfj5pgte6lva6n0eqidf94r4g", "1F8y5h1xq_Ua4Hak16SbJA"]),
        (
            "日本語 🏔️.txt",
            [
                "kqldf386k9o9hcsdt53dmfutseu3sjv8qh7u6m9pk46ej1u10uf0",
                "8ifer3fgcrrfjllp88e5arbjaq3i3dm6g85be9j6hutatngustrg",
                "RJ7tjfBm9vnWuUIcVW1zVochtsaCCrcmZo-6rt4e53c",
            ],
        ),
        (
            "exactly 16 bytes",
            [
                "m7rnrhiv3khl941vf9q04jckhrhmfqiflq1aq4v7qdbnd7m9m600",
                "c4c0m4r840740c7to4bpvrgk7sogp14jdkho1lspinn1ob5mdjcg",
                "YRgLE2ggDkAw_cEXn-4UPzEMhJNtI4DXmZXuHCy2bNk",
            ],
        ),
        ("exactly fifteen", ["eislsqbc6iov9grmdt5s44ea6g", "b0o7t6qrm5qgj7u0h0thv9di78", "WDB-m1uxdQmfwIg7H6WyOg"]),
        (
            "two  spaces and 100%.txt",
            [
                "njl9as75mk9bpr58mim78iraib10om60upquq0j26k8qloso39c0",
                "613v7vq0bibjccge6kebvb43cltptml600bq9sdehdjkusvd2320",
                "MEfz_0BclzYyDjUcv6yDZXue2qYAF6TxrotnT3PtEMQ",
            ],
        ),
        (
            "report-v2001-02-03-040506-123.txt",
            [
                "rdvd2cp5gbu51in5scbho71utk-v2001-02-03-040506-123",
                "nkiglfqoris9np4mm1fi9folf4-v2001-02-03-040506-123",
                "vSUKv1jcuJvklrBfJL8VeQ-v2001-02-03-040506-123",
            ],
        ),
        (
            ".potato-v2001-02-03-040506-123",
            [
                "8jd0ohd0ql0fbf71c0siv7s29c-v2001-02-03-040506-123",
                "fk3f3bm7ofqs1hgchcgpnevpls-v2001-02-03-040506-123",
                "fQbxrsfD9cDGDIshm7v5rw-v2001-02-03-040506-123",
            ],
        ),
        (
            "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn",
            [
                "jgoa00nko4e31a5eldrahh09njpduebvi07n9c5a85nh7ifo07pj2htcmrvchku4nsavr9h01nf7erggogvvrju81oeoh2vpcme6jt9jj1ko9drkelr1s39qi1skmlh2486gqr2h1j4kpheciqhvsu339kc3jc2dub0rfiv8ifciicbir96d3591nkoo4mgigajaqqfitb2u90sa46v330ol2v8qlh0jgob337g",
                "qi6j9s0pk38fk8um2389umvj10a7ou4c7iv4u5ie3lprb1n8imq796206ujmpoegpmqtji598qv0huc1q5enr1veq6bl36pu6c93vpjro8sio91b0n6mdjm722i0nrq00l1ie51ktj2up0f5uhhadd7g2vtb6qqsrhdr35pn03dnk5h0duv6mdemtfgn5dfurrhksfobs9l3f1pt0ukm1dg79vh0ni86lkcuah8",
                "1I008Bmg0Poj1hDQn1vzCBR8eIw8vk8WTh1ztYbolbR0mEA3p2zh0M212cipRr4I-YHRXX2H7tGXUZs-MxI_5nvCOSwkKwXNZs7HEKQL70AFQycUNOzF7IHl9GKmtPAX-rNrXNxbsZc3ANt6FiBvvms11uvhcrX-3uNOPwviajeHPQepYLYHT-ILyQatGeVF",
            ],
        ),
        (
            "nnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnnn",
            [
                "mek27196kepmudlg30jji5fv02v3e0ac0g7a3sab8dg7r7lg7vcvbrfkbo5v0994o8lqmr287f4gh0l5in4cp00tl7ubptboh58u15sd2u81v6fgbsbrqj4g20sbqtokd6n4qltmc8db4bicb4sq5is3odj78dahgi0fb81un75t5vb3iqh8q80sfr6h1uq69eg71jd351o3t3f3ncl85rbe188hofialjsm22lon1gtmmu38h314nm72ushq2b0",
                "gnjfd5llhq2o4t0hloord663ia3fpnmf9g3oj5qt203ra92bkauqc0ehbtd5j2f5hjebda1g0oohd882dkbf2q1c557kop8bj5b8c1mdu2oukqkoff894mc2mlcca7bpg1quh5knb5tt7o5qqel04qh5f6cncblulksje52i5no8gt75pr6tf6a96067op98q1j2hvbl2i7ku4v3475bhrl3u1catcioggkmlbsi5aa3tncccgoo26fqvm3tlque",
                "heb2lrWOhYJ0Ea4xtpjDkob83s9MB4mXXRAHtSRLor2mAdFfWlmJ5YzctqgwBjEWoQJtFvFoLClPTGULmVaGBs3wsepqmHvQklmCtVjFHXmAdeiWl1l70-C606oCaiV5mXYuvq05NxRSLfCIdOXOzdeZSTAMfGUo0GYo_XUUj08T4yHKuO6j8FiusliEKWqvkiqUPt2MZDGBGfr9h9rrzg",
            ],
        ),
    ];

    #[test]
    fn names_are_the_same_as_those_of_rclone() {
        let base64 = [("vaultEncoding", "base64")];
        let all = [
            names(&KNOWN_PASSWORD, "", &[]),
            names(&KNOWN_PASSWORD, SECOND, &[]),
            names(&KNOWN_PASSWORD, SECOND, &base64),
        ];
        for (name, sealed) in KNOWN {
            for (names, sealed) in all.iter().zip(sealed) {
                assert_eq!(names.seal(name, false), sealed, "{name}");
                assert_eq!(names.open(sealed, false), Found::Name(name.to_owned()));
                assert_eq!(names.fits(name, false).is_ok(), sealed.len() <= 255, "{name}");
            }
        }
        let path = "/mr77j3uei5a2p6b610hspnndpg/t9n1r2db699eqpc2h227ljjrb4/icr6dddhfart2g4ufk1q49oro0";
        assert_eq!(all[1].path("/1/12/123", false), path);
        assert_eq!(all[1].path("/1/12/123/", true), path);
        assert_eq!(all[1].path("/", true), "/");
        let longest = |names: &Names| (1..).take_while(|size| names.fits(&"n".repeat(*size), false).is_ok()).count();
        for (names, most) in all.iter().zip([143, 143, 175]) {
            assert_eq!(longest(names), most);
            let Err(Error::Refused(why)) = names.fits(&"n".repeat(most + 1), false) else { panic!("{most}") };
            assert!(why.contains(&format!(" {most} ")), "{why}");
        }
    }

    #[test]
    fn turned_names_are_the_same_as_those_of_rclone() {
        let turned = [("vaultNames", "obfuscate")];
        let (right, other) = (names(&KNOWN_PASSWORD, "", &turned), names(&password(), "", &turned));
        for (name, sealed) in [
            ("a", "97.c"),
            ("Grüsse aus Zürich.txt", "19.eP\u{b9}QQC ySQ x\u{b9}PGAF.RVR"),
            ("Gru\u{308}sse.txt", "15.aLO\u{318}MMy.NRN"),
            ("日本語 🏔️.txt", "64.\u{6526}\u{676d}\u{8adf} \u{1f315}\u{fe50}.MQM"),
            ("Wow! 100% (2).txt", "101.cuC!! 433% (5).zDz"),
            ("09 AZ az.mp3", "93.43 Xw xW.JM7"),
            ("report-v2001-02-03-040506-123.txt", "42.NALKNP-v2001-02-03-040506-123.PTP"),
            (".potato-v2001-02-03-040506-123", "197.-v2001-02-03-040506-123.rqvcvq"),
            ("no end-v2001-02-03-040506-123", "52-v2001-02-03-040506-123.uv luk"),
            ("!", "33.!!"),
            ("\u{ff}\u{a0}\u{100}\u{ffef}\u{10fffd}", "139.\u{d5}\u{d6}\u{10d}\u{fffc}\u{10ff0a}"),
        ] {
            assert_eq!(right.seal(name, false), sealed);
            assert_eq!(right.open(sealed, false), Found::Name(name.to_owned()));
        }
        // Every sign there is comes back.
        for sign in (1..=u32::from(char::MAX)).step_by(7).chain(1..0x400).filter_map(char::from_u32) {
            let name = format!("{sign}a");
            if sign != '/' {
                assert_eq!(right.open(&right.seal(&name, true), true), Found::Name(name));
            }
        }
        let long = right.seal(&"n".repeat(251), false);
        assert!(long.starts_with("218.KK") && long.len() == 255 && right.fits(&"n".repeat(251), false).is_ok());
        let Err(Error::Refused(why)) = right.fits(&"n".repeat(253), true) else { panic!("too long") };
        assert!(why.contains(" 251 "), "{why}");
        // They say nothing for a password, and not always something against one.
        assert!(!right.prove(true) && !right.prove(false));
        let sealed = (0..500).map(|number| right.seal(&format!("file {number}.txt"), false));
        assert!(sealed.filter(|sealed| matches!(other.open(sealed, false), Found::Name(_))).count() < 500);
        for foreign in ["", "a", "Letter.txt", "256.c", "-1.c", "97.c!", "!.a"] {
            assert_eq!(right.open(foreign, false), Found::Foreign, "{foreign}");
        }
        assert_eq!((right.open("98.c", false), right.open("097.c", false)), (Found::Locked, Found::Odd));
    }

    #[test]
    fn a_time_at_the_end_stays_in_files_but_not_in_folders() {
        let names = names(&KNOWN_PASSWORD, "", &[]);
        for name in ["a-v2001-02-03-040506-123", "a-v2000-02-29-235959-000.gz", "-v2001-02-03-040506-123"] {
            let (file, folder) = (names.seal(name, false), names.seal(name, true));
            assert_eq!(names.open(&file, false), Found::Name(name.to_owned()));
            assert_eq!(names.open(&folder, true), Found::Name(name.to_owned()));
            assert!(file.contains("-v200") && !folder.contains('-'), "{name}");
        }
        // Only the last one of two.
        let twice = "a-v2001-02-03-040506-123-v2002-02-03-040506-123.txt";
        let sealed = names.seal(twice, false);
        assert!(sealed.ends_with("-v2002-02-03-040506-123") && !sealed.contains("2001"));
        assert_eq!(names.open(&sealed, false), Found::Name(twice.to_owned()));
        let none = ["1900-02-29-040506-123", "2001-13-03-040506-123", "2001-02-03-240506-123", "2001-02-03-04050-1234"];
        for time in none.iter().chain(&["2001-02-03-040506-123.tar.gz"]) {
            assert!(!names.seal(&format!("a-v{time}"), false).contains('-'), "{time}");
        }
        // Letters of more than one byte where a time would start, and a name that is shorter than a time.
        for name in ["ü-v2001-02-03-040506-123", "日本語日本語日本語.txt", "ü"] {
            assert_eq!(names.open(&names.seal(name, false), false), Found::Name(name.to_owned()));
        }
    }

    #[test]
    fn a_name_that_cannot_be_read_is_never_shown() {
        let (right, wrong) = (names(&KNOWN_PASSWORD, "", &[]), names(&password(), "", &[]));
        let sealed: Vec<_> = (0..2000).map(|number| right.seal(&format!("file {number}.txt"), false)).collect();
        assert!(sealed.iter().all(|sealed| wrong.open(sealed, false) != Found::Foreign));
        assert!(sealed.iter().filter(|sealed| wrong.open(sealed, false) != Found::Locked).count() < 3);
        for foreign in ["", "a", "Letter.txt", "npt5rrgkf9ppb9qs34n36nuns", "npt5rrgkf9ppb9qs34n36nuns8a", "ü"] {
            assert_eq!(right.open(foreign, false), Found::Foreign, "{foreign}");
        }
        // The same in capital letters would be written in another way, so nobody could open or delete it.
        assert_eq!(right.open("NPT5RRGKF9PPB9QS34N36NUNS8", false), Found::Odd);
        for strange in [".", "..", "a/b", "a\0b"] {
            let sealed = right.seal_one(&Signs::Letters(BASE32_DNSSEC), strange);
            assert_eq!(right.open(&sealed, false), Found::Odd, "{strange}");
        }
    }

    #[test]
    fn names_stay_as_they_are_where_rclone_leaves_them() {
        let folders = names(&KNOWN_PASSWORD, "", &[("vaultFolders", "off")]);
        assert_eq!(folders.path("/Notes/Deep/a", false), "/Notes/Deep/npt5rrgkf9ppb9qs34n36nuns8");
        assert_eq!(folders.path("/Notes/Deep", true), "/Notes/Deep");
        assert_eq!((folders.prove(true), folders.prove(false)), (false, true));
        for (end, real) in [("", ".bin"), (".jpg", ".jpg"), ("jpg", ".jpg"), ("None", "")] {
            let off = names(&KNOWN_PASSWORD, "", &[("vaultNames", "off"), ("vaultSuffix", end)]);
            assert_eq!(off.path("/Notes/a.txt", false), format!("/Notes/a.txt{real}"));
            assert_eq!(off.path("/Notes/a.txt", true), "/Notes/a.txt");
            assert_eq!(off.open(&format!("a.txt{real}"), false), Found::Name("a.txt".to_owned()));
            assert_eq!(off.open("a.other", false) == Found::Foreign, !real.is_empty());
            assert_eq!(off.open(real, false), Found::Foreign, "no name is left");
            assert!(!off.prove(true) && !off.prove(false));
        }
    }

    #[test]
    fn what_mountli_does_not_know_is_refused() {
        for (name, value) in [
            ("vaultNames", "strange"),
            ("vaultEncoding", "base32768"),
            ("vaultEncoding", "strange"),
            ("vaultFolders", "strange"),
        ] {
            let way = Way::of(&Target::new(Provider::WebDav, &[(name, value)]));
            assert!(matches!(way, Err(Error::Vault(_))), "{name} {value}");
        }
    }
}
