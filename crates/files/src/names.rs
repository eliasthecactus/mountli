//! Which names stay on this device, and how the second version of a file is called.

use unicode_normalization::UnicodeNormalization;

const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

const START: &str = " (from this device, ";

/// Files that systems and programs write for themselves. On a server they would only be in the way of others. If such a
/// file gets a normal name later, as many programs do when they save, it is sent like any other.
pub fn stays_here(name: &str) -> bool {
    const WHOLE: [&str; 6] = [".DS_Store", ".localized", "Thumbs.db", "desktop.ini", ".Trashes", ".directory"];
    const STARTS: [&str; 9] =
        ["._", "~$", ".~lock.", ".fuse_hidden", ".goutputstream-", ".nfs", ".sb-", ".Trash-", ".mountli-"];
    const ENDS: [&str; 4] = [".swp", ".swx", ".crdownload", ".part"];
    WHOLE.iter().any(|known| name.eq_ignore_ascii_case(known))
        || STARTS.iter().any(|start| name.starts_with(start))
        || (name.starts_with('.') && ENDS[..2].iter().any(|end| name.ends_with(end)))
        || ENDS[2..].iter().any(|end| name.ends_with(end))
        // Word writes the new version into one of these, and moves the old version to another one.
        || (name.starts_with("~WR") && name.ends_with(".tmp"))
}

const LIBRE: (&str, char) = (".~lock.", '#');
const OFFICE: &str = "~$";

/// Whether a program writes a file with this name next to a document as long as that is open.
pub fn is_sign(name: &str) -> bool {
    name.starts_with(OFFICE) || (name.starts_with(LIBRE.0) && name.ends_with(LIBRE.1))
}

/// Which of these names belongs to a sign. LibreOffice, Excel and PowerPoint put something in front of the name. Word
/// puts it over the first two letters, and over fewer if the name is short. Nothing if two of them fit.
pub fn document<'a>(sign: &str, names: impl IntoIterator<Item = &'a str>) -> Option<usize> {
    let names: Vec<_> = names.into_iter().collect();
    if let Some(name) = sign.strip_prefix(LIBRE.0).and_then(|name| name.strip_suffix(LIBRE.1)) {
        return names.iter().position(|found| *found == name);
    }
    let rest = sign.strip_prefix(OFFICE).filter(|rest| !rest.is_empty())?;
    let word = |name: &str| {
        let hidden = match name.rsplit_once('.').map_or(name, |(stem, _)| stem).chars().count() {
            0..=6 => return false,
            7 => 1,
            _ => 2,
        };
        !is_sign(name) && name.char_indices().nth(hidden).is_some_and(|(at, _)| name[at..] == *rest)
    };
    let mut found = names.iter().enumerate().filter(|(_, name)| word(name));
    let exact = names.iter().position(|found| *found == rest);
    exact.or_else(|| found.next().filter(|_| found.next().is_none()).map(|(at, _)| at))
}

/// Another name if somebody has this one already, such as `Letter (1).txt`.
pub fn numbered(name: &str, number: u32) -> String {
    match name.rfind('.') {
        _ if number == 0 => name.to_owned(),
        Some(dot) if dot > 0 => format!("{} ({number}){}", &name[..dot], &name[dot..]),
        _ => format!("{name} ({number})"),
    }
}

/// Names that a person never wants on the server, such as `node_modules` or `*.tmp`. A `*` stands for any text and a `?`
/// for one sign. Capital letters make no difference.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Never(Vec<Vec<char>>);

impl Never {
    /// Spaces around a pattern and empty ones do not count.
    pub fn new<T: AsRef<str>>(patterns: impl IntoIterator<Item = T>) -> Self {
        let signs = |pattern: T| plain(pattern.as_ref().trim());
        Self(patterns.into_iter().map(signs).filter(|pattern| !pattern.is_empty()).collect())
    }

    /// Why this cannot be a pattern.
    pub fn wrong(pattern: &str) -> Option<&'static str> {
        let pattern = pattern.trim();
        if pattern.contains(['/', '\\']) {
            Some("a pattern is about a name, so it has no slash")
        } else if !pattern.is_empty() && pattern.chars().all(|sign| sign == '*' || sign == '?') {
            Some("this pattern fits every name, so nothing would ever be uploaded")
        } else {
            None
        }
    }

    /// Whether something new with this name stays on this device.
    pub fn stays(&self, name: &str) -> bool {
        if stays_here(name) {
            return true;
        }
        let name = if self.0.is_empty() { Vec::new() } else { plain(name) };
        self.0.iter().any(|pattern| fits(pattern, &name))
    }

    /// The same for something in this folder, which may be a folder that stays itself.
    pub fn stays_in(&self, folder: &str, name: &str) -> bool {
        folder.split('/').chain([name]).any(|name| self.stays(name))
    }
}

/// An `ü` can be one sign or two, depending on who has written it.
fn plain(text: &str) -> Vec<char> {
    text.nfc().flat_map(char::to_lowercase).collect()
}

fn fits(pattern: &[char], name: &[char]) -> bool {
    let (mut at, mut next) = (0, 0);
    // The last `*`, and how much of the name it takes.
    let mut star: Option<(usize, usize)> = None;
    while next < name.len() {
        match pattern.get(at) {
            Some('*') => {
                star = Some((at, next));
                at += 1;
            }
            Some(sign) if *sign == '?' || *sign == name[next] => (at, next) = (at + 1, next + 1),
            _ => match &mut star {
                Some((before, taken)) => {
                    *taken += 1;
                    (at, next) = (*before + 1, *taken);
                }
                None => return false,
            },
        }
    }
    pattern[at..].iter().all(|sign| *sign == '*')
}

/// The name and its ending, with the dot.
pub fn split(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name, ""),
    }
}

/// `Floor plan.dwg` becomes `Floor plan (from this device, 31 Dec).dwg`.
pub fn second(name: &str, (day, month): (u32, u32), number: u32) -> String {
    let (stem, end) = split(name);
    // The second version of a second version is still only that.
    let stem = match stem.rfind(START) {
        Some(at) if stem.ends_with(')') => &stem[..at],
        _ => stem,
    };
    let month = MONTHS[(month as usize).clamp(1, 12) - 1];
    let number = if number > 1 { format!(", {number}") } else { String::new() };
    let addition = format!("{START}{day} {month}{number})");
    // Most systems allow 255 bytes.
    let room = 255_usize.saturating_sub(addition.len() + end.len());
    let cut = stem.char_indices().map(|(at, sign)| at + sign.len_utf8()).take_while(|at| *at <= room).last();
    format!("{}{addition}{end}", &stem[..cut.unwrap_or(0)])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_name_gets_a_number() {
        assert_eq!(numbered("Letter.txt", 0), "Letter.txt");
        assert_eq!(numbered("Letter.txt", 1), "Letter (1).txt");
        assert_eq!(numbered(".profile", 2), ".profile (2)");
        assert_eq!(numbered("Letters", 3), "Letters (3)");
    }

    #[test]
    fn the_second_version_keeps_its_ending() {
        assert_eq!(second("Floor plan.dwg", (31, 12), 1), "Floor plan (from this device, 31 Dec).dwg");
        assert_eq!(second(".profile", (1, 1), 2), ".profile (from this device, 1 Jan, 2)");
        assert_eq!(second("A (from this device, 31 Dec).txt", (1, 1), 1), "A (from this device, 1 Jan).txt");
        let long = second(&format!("{}.txt", "ü".repeat(120)), (1, 1), 1);
        assert!(long.len() <= 255 && long.ends_with("1 Jan).txt"), "{long}");
    }

    #[test]
    fn what_programs_write_for_themselves_stays_here() {
        for name in
            [".DS_Store", "._Letter.txt", "~$Letter.docx", ".~lock.Letter.odt#", ".Letter.txt.swp", "~WRL0001.tmp"]
        {
            assert!(stays_here(name), "{name}");
        }
        for name in ["Letter.txt", ".profile", "a~$b", "swp", "x.swp", ".gitignore", "x.tmp"] {
            assert!(!stays_here(name), "{name}");
        }
    }
    #[test]
    fn a_person_can_name_more_that_stays_here() {
        let never = Never::new(["node_modules", " *.TMP ", "", "draft-??.*", "*cache*", "Entwürfe"]);
        for name in [
            "node_modules",
            "Node_Modules",
            "a.tmp",
            ".tmp",
            "draft-01.txt",
            "my cache 2",
            "cache",
            ".DS_Store",
            "Entwu\u{308}rfe",
        ] {
            assert!(never.stays(name), "{name}");
        }
        for name in ["node_modules2", "a.tmp2", "draft-1.txt", "draft-011.txt", "cach", "Letter.txt"] {
            assert!(!never.stays(name), "{name}");
        }
        assert!(!Never::default().stays("node_modules") && Never::default().stays(".DS_Store"));
        assert!(Never::wrong("build/out").is_some() && Never::wrong(" ** ").is_some());
        assert!(Never::wrong("*.iso").is_none() && Never::wrong("").is_none());
        // Many stars do not make it slow.
        assert!(!Never::new(["*a".repeat(40) + "b"]).stays(&"a".repeat(250)));
    }

    #[test]
    fn a_sign_leads_to_its_document() {
        let names =
            ["Letter.docx", "Meeting notes.docx", "01 Offer.docx", "02 Offer.docx", "Budget.xlsx", "Reports.doc"];
        let found = |sign| document(sign, names).map(|at| names[at]);
        assert_eq!(found("~$Letter.docx"), Some("Letter.docx"));
        assert_eq!(found("~$eting notes.docx"), Some("Meeting notes.docx"));
        assert_eq!(found("~$eports.doc"), Some("Reports.doc"));
        assert_eq!(found("~$Budget.xlsx"), Some("Budget.xlsx"));
        assert_eq!(found(".~lock.Budget.xlsx#"), Some("Budget.xlsx"));
        assert_eq!(found("~$ Offer.docx"), None, "nobody knows which one");
        assert_eq!(found("~$"), None);
        assert_eq!(document("~$üsse.docx", ["Grüsse.docx"]), None);
        assert!(is_sign("~$a.docx") && is_sign(".~lock.a.odt#") && !is_sign("a.docx") && !is_sign(".~lock.a"));
    }
}
