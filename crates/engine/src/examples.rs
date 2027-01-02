//! Made-up locations, to try the interface, to test it and to take the pictures for the documentation.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::{
    Activity, Conflict, Entry, Event, Found, Kept, Kind, Listing, Location, Place, Provider, Space, Trash, Trashed,
    Version, Waiting,
};

const MB: u64 = 1_000_000;
const GB: u64 = 1_000 * MB;
const MINUTE: u64 = 60;
const HOUR: u64 = 60 * MINUTE;

fn activity(kind: Kind, name: &str, place: Place, event: Event) -> Activity {
    Activity { name: name.to_owned(), kind, place, event }
}

fn location(id: &str, name: &str, provider: Provider, place: Place, activity: Vec<Activity>) -> Location {
    Location {
        id: id.to_owned(),
        name: name.to_owned(),
        provider,
        address: format!("{id}.example.ch"),
        options: Default::default(),
        read_only: false,
        never: Vec::new(),
        everything: false,
        save_money: false,
        photos: String::new(),
        versions: matches!(provider, Provider::WebDav | Provider::S3),
        trash: provider == Provider::WebDav,
        folder: None,
        paused: false,
        problem: None,
        place,
        waiting: Waiting::default(),
        conflicts: Vec::new(),
        refused: Vec::new(),
        missing: Vec::new(),
        shared: Vec::new(),
        deletions: 0,
        unreachable_since: None,
        space: Space { used: 0, limit: 20 * GB },
        activity,
        kept: Vec::new(),
    }
}

pub fn locations() -> Vec<Location> {
    use Event::*;
    use Kind::*;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
    let ago = |seconds| now.saturating_sub(seconds);
    let kept = |kinds: &[(Kind, &str)]| {
        let number = 1..;
        number.zip(kinds).map(|(id, (kind, name))| Kept { id, kind: *kind, name: (*name).to_owned() }).collect()
    };
    // What the person chose in the catalogue of the interface.
    let preset = |name: &str| [("preset".to_owned(), name.to_owned())].into();

    vec![
        Location {
            waiting: Waiting { changes: 2, bytes: 214 * MB, saving: false },
            space: Space { used: 3_200 * MB, limit: 20 * GB },
            kept: kept(&[(Folder, "Meeting notes"), (File, "Budget 2027.xlsx")]),
            options: preset("nextcloud"),
            ..location(
                "cloud",
                "Nextcloud",
                Provider::WebDav,
                Place::Sending,
                vec![
                    activity(File, "Offer Meiringen.docx", Place::Sending, Sending { percent: 64 }),
                    activity(File, "Site photos.zip", Place::Sending, Queued { bytes: 212 * MB }),
                    activity(File, "Budget 2027.xlsx", Place::Both, Saved { at: ago(3 * MINUTE), files: 1 }),
                    activity(Folder, "Meeting notes", Place::Both, Saved { at: ago(25 * MINUTE), files: 12 }),
                    activity(Image, "Aare bridge.jpg", Place::Both, Opened { at: ago(34 * MINUTE) }),
                ],
            )
        },
        Location {
            conflicts: vec![Conflict {
                id: 1,
                mine: "/House/Floor plan (from this device, 31 Dec).dwg".to_owned(),
                other: "/House/Floor plan.dwg".to_owned(),
                at: ago(2 * HOUR),
            }],
            space: Space { used: 1_100 * MB, limit: 20 * GB },
            kept: kept(&[(Folder, "Scans")]),
            ..location(
                "nas",
                "NAS at home",
                Provider::Sftp,
                Place::Conflict,
                vec![
                    activity(File, "Floor plan.dwg", Place::Conflict, Changed),
                    activity(File, "Insurance 2026.pdf", Place::Both, Saved { at: ago(3 * HOUR), files: 1 }),
                    activity(Folder, "Scans", Place::Both, Saved { at: ago(26 * HOUR), files: 48 }),
                    activity(Image, "Family.heic", Place::Server, Listed { bytes: 3 * MB }),
                ],
            )
        },
        Location {
            read_only: true,
            options: preset("b2"),
            space: Space { used: 40 * MB, limit: 5 * GB },
            ..location(
                "backups",
                "Backups",
                Provider::S3,
                Place::Server,
                vec![
                    activity(File, "laptop-2026-12-31.tar.zst", Place::Server, Listed { bytes: 8_400 * MB }),
                    activity(File, "laptop-2026-12-30.tar.zst", Place::Server, Listed { bytes: 8_390 * MB }),
                    activity(File, "mail-2026-12.zip", Place::Both, Opened { at: ago(27 * HOUR) }),
                ],
            )
        },
        Location {
            waiting: Waiting { changes: 1, bytes: 12_000, saving: false },
            unreachable_since: Some(ago(45 * MINUTE)),
            space: Space { used: 100 * MB, limit: 5 * GB },
            kept: kept(&[(File, "index.html")]),
            ..location(
                "web",
                "Old web server",
                Provider::Sftp,
                Place::Unreachable,
                vec![
                    activity(File, "index.html", Place::Unreachable, Held),
                    activity(Folder, "assets", Place::Both, Saved { at: ago(4 * HOUR), files: 7 }),
                ],
            )
        },
    ]
}

pub fn versions() -> Vec<Version> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
    let version =
        |id: &str, size, hours| Version { id: id.to_owned(), size, modified: now.saturating_sub(hours * HOUR) };
    vec![version("3", 82_000, 2), version("2", 79_000, 26), version("1", 41_000, 170)]
}

pub fn trash() -> Trash {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
    let item = |id: &str, kind, name: &str, place: &str, size, hours| Trashed {
        id: id.to_owned(),
        name: name.to_owned(),
        kind,
        place: place.to_owned(),
        size: Some(size),
        deleted: Some(now.saturating_sub(hours * HOUR)),
    };
    let items = vec![
        item("3", Kind::File, "Offer Meiringen (draft).docx", "/", 1_900_000, 1),
        item("2", Kind::Folder, "Site visit", "/Pictures", 86 * MB, 27),
        item("1", Kind::File, "Minutes October.pdf", "/Meeting notes", 410_000, 260),
    ];
    Trash { items, more: false }
}

/// What is in every made-up location.
pub fn found(text: &str) -> Vec<Found> {
    let text = text.to_lowercase();
    let entries = listing().entries.into_iter().filter(|entry| entry.name.to_lowercase().contains(&text));
    entries.map(|entry| Found { entry, folder: 1, path: "/".to_owned() }).collect()
}

pub fn listing() -> Listing {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_secs());
    let entry = |id, kind, name: &str, size, hours, place, kept| Entry {
        id,
        name: name.to_owned(),
        kind,
        size,
        modified: now.saturating_sub(hours * HOUR),
        place,
        kept,
        taken: None,
    };
    Listing {
        folder: 1,
        way: Vec::new(),
        entries: vec![
            entry(2, Kind::Folder, "Meeting notes", 0, 1, Place::Both, true),
            entry(3, Kind::Folder, "Pictures", 0, 700, Place::Both, false),
            entry(4, Kind::Image, "Aare bridge.jpg", 4 * MB, 20, Place::Both, false),
            entry(5, Kind::File, "Budget 2027.xlsx", 84_000, 1, Place::Both, true),
            entry(6, Kind::File, "Offer Meiringen.docx", 2 * MB, 0, Place::Sending, false),
            entry(7, Kind::File, "Site photos.zip", 212 * MB, 30, Place::Server, false),
        ],
    }
}
