//! Which names stay on this device, and how the second version of a file is called.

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
}
