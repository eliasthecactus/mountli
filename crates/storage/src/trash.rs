//! What was deleted on a server and can come back, where the server keeps it anyway.
//!
//! Mountli lists it and puts it back. It never empties a trash, and never deletes anything in there.

mod dropbox;
mod google;
mod nextcloud;

use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use crate::{AWAY, UNFINISHED};

pub use nextcloud::Bin;

/// Nobody reads a longer list. The newest ones are in it.
const SHOWN: usize = 500;
/// Where every item costs a question or two, nobody waits longer than this for the rest.
const ENOUGH: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trashed {
    /// What the server calls it.
    pub id: String,
    pub name: String,
    /// The folder that it was in, from the top of the location.
    pub place: String,
    pub folder: bool,
    pub size: Option<u64>,
    /// Not every service says it.
    pub deleted: Option<SystemTime>,
}

/// The newest first.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trash {
    pub items: Vec<Trashed>,
    /// The server has more than this.
    pub more: bool,
}

impl Trash {
    fn new(mut items: Vec<Trashed>, more: bool) -> Self {
        // Without a time, they stay in the order of the service.
        items.sort_by_key(|item| std::cmp::Reverse(item.deleted));
        let more = more || items.len() > SHOWN;
        items.truncate(SHOWN);
        Self { items, more }
    }
}

/// Where something is after it came back.
pub struct Back {
    pub place: String,
    /// What the server calls it now.
    pub name: String,
    /// What it should be called.
    pub wanted: String,
    pub folder: bool,
}

/// What people know something by. Mountli gives a folder a hidden name before it deletes it, and that one ends up in the
/// trash. Nothing for what nobody has ever seen.
fn known_as(name: &str) -> Option<&str> {
    if let Some(hidden) = name.strip_prefix(AWAY) {
        // An older Mountli did not write down the old name. Without the dot, people see it at least.
        return Some(hidden.splitn(4, '-').nth(3).filter(|name| fits(name)).unwrap_or(&name[1..]));
    }
    (fits(name) && !name.starts_with(UNFINISHED)).then_some(name)
}

/// Whether this is the name of one thing, and not a way to another.
fn fits(name: &str) -> bool {
    !matches!(name, "" | "." | "..") && !name.contains('/')
}

fn join(place: &str, name: &str) -> String {
    format!("{}/{name}", place.trim_end_matches('/'))
}

/// A name next to one that is taken, in the way that Nextcloud writes it.
pub fn beside(name: &str, folder: bool, count: usize) -> String {
    let again = if count == 1 { "(restored)".to_owned() } else { format!("(restored {count})") };
    match name.rsplit_once('.') {
        Some((stem, end)) if !folder && !stem.is_empty() => format!("{stem} {again}.{end}"),
        _ => format!("{name} {again}"),
    }
}

#[cfg(test)]
mod tests {
    use std::time::UNIX_EPOCH;

    use super::*;

    #[test]
    fn a_folder_that_mountli_has_deleted_keeps_its_name() {
        assert_eq!(known_as(&crate::away_from("Trip - 2026")), Some("Trip - 2026"));
        assert_eq!(known_as(".mountli-away-18abc-3f-2"), Some("mountli-away-18abc-3f-2"));
        assert_eq!(known_as(".mountli-away-18abc-3f-2-"), Some("mountli-away-18abc-3f-2-"));
        assert_eq!(known_as(".mountli-away-18abc-3f-2-.."), Some("mountli-away-18abc-3f-2-.."));
        assert_eq!(known_as("Letter.txt"), Some("Letter.txt"));
        for nobody in [".mountli-18abc-3f-2", "", ".", "..", "a/b"] {
            assert_eq!(known_as(nobody), None, "{nobody}");
        }
    }

    #[test]
    fn a_second_name_keeps_the_ending() {
        assert_eq!(beside("Plan.txt", false, 1), "Plan (restored).txt");
        assert_eq!(beside("Plan.txt", false, 3), "Plan (restored 3).txt");
        assert_eq!(beside("Version 1.5", true, 1), "Version 1.5 (restored)");
        assert_eq!(beside(".profile", false, 1), ".profile (restored)");
    }

    #[test]
    fn a_long_trash_shows_the_newest() {
        let item = |second: u64| Trashed {
            id: second.to_string(),
            name: "a".to_owned(),
            place: "/".to_owned(),
            folder: false,
            size: None,
            deleted: Some(UNIX_EPOCH + Duration::from_secs(second)),
        };
        let trash = Trash::new((0..SHOWN as u64 + 1).map(item).collect(), false);
        assert!(trash.more);
        assert_eq!((trash.items.len(), trash.items[0].id.as_str()), (SHOWN, "500"));
        assert!(!Trash::new(vec![item(1)], false).more);
    }
}
