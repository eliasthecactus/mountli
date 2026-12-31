//! Made-up locations, to try the interface, to test it and to take the pictures for the documentation.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::{Activity, Event, Kind, Location, Place, Provider, Space, Waiting};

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
        read_only: false,
        place,
        waiting: Waiting::default(),
        conflicts: 0,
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
    let kept = |names: &[&str]| names.iter().map(|&name| name.to_owned()).collect();

    vec![
        Location {
            waiting: Waiting { files: 2, bytes: 214 * MB },
            space: Space { used: 3_200 * MB, limit: 20 * GB },
            kept: kept(&["Meeting notes", "Budget 2027.xlsx"]),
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
            conflicts: 1,
            space: Space { used: 1_100 * MB, limit: 20 * GB },
            kept: kept(&["Scans"]),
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
            waiting: Waiting { files: 1, bytes: 12_000 },
            unreachable_since: Some(ago(45 * MINUTE)),
            space: Space { used: 100 * MB, limit: 5 * GB },
            kept: kept(&["index.html"]),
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
