//! What the kernel knows as numbers, Mountli knows as paths. A number stays the same as long as Mountli runs.

use std::{
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant, UNIX_EPOCH},
};

use fuser::{FileAttr, FileType, INodeNo};
use mountli_storage::Entry;

/// How long a listing counts as current. The kernel may use it without asking for the same time.
pub const FRESH: Duration = Duration::from_secs(10);

/// What was in a folder at one moment. Whoever works with it keeps it until the end, so that a folder never looks empty
/// just because its listing became too old in between.
#[derive(Default)]
pub struct Listing {
    pub order: Vec<u64>,
    pub names: HashMap<String, u64>,
}

pub struct Node {
    pub path: String,
    pub entry: Entry,
    pub parent: u64,
    children: Option<(Instant, Arc<Listing>)>,
}

pub struct Tree {
    nodes: HashMap<u64, Node>,
    numbers: HashMap<String, u64>,
    next: u64,
}

impl Tree {
    pub fn new() -> Self {
        let entry = Entry { name: String::new(), folder: true, size: 0, modified: None };
        let root = Node { path: "/".to_owned(), entry, parent: 1, children: None };
        Self { nodes: HashMap::from([(1, root)]), numbers: HashMap::from([("/".to_owned(), 1)]), next: 2 }
    }

    pub fn get(&self, number: u64) -> Option<&Node> {
        self.nodes.get(&number)
    }

    /// The content of a folder, if it was listed a moment ago.
    pub fn listing(&self, number: u64) -> Option<Arc<Listing>> {
        let (listed, listing) = self.nodes.get(&number)?.children.as_ref()?;
        (listed.elapsed() < FRESH).then(|| listing.clone())
    }

    pub fn store(&mut self, parent: u64, entries: Vec<Entry>) -> Arc<Listing> {
        let folder = self.nodes.get(&parent).map_or("", |node| node.path.trim_end_matches('/')).to_owned();
        let mut listing = Listing::default();
        for entry in entries {
            let path = format!("{folder}/{}", entry.name);
            let number = *self.numbers.entry(path.clone()).or_insert_with(|| {
                self.next += 1;
                self.next - 1
            });
            listing.names.insert(entry.name.clone(), number);
            let known = self.nodes.remove(&number).and_then(|node| node.children);
            self.nodes.insert(number, Node { path, entry, parent, children: known });
            listing.order.push(number);
        }
        let listing = Arc::new(listing);
        if let Some(node) = self.nodes.get_mut(&parent) {
            node.children = Some((Instant::now(), listing.clone()));
        }
        listing
    }
}

impl Node {
    pub fn kind(&self) -> FileType {
        if self.entry.folder { FileType::Directory } else { FileType::RegularFile }
    }

    pub fn about(&self, number: u64) -> FileAttr {
        let time = self.entry.modified.unwrap_or(UNIX_EPOCH);
        FileAttr {
            ino: INodeNo(number),
            size: self.entry.size,
            blocks: self.entry.size.div_ceil(512),
            atime: time,
            mtime: time,
            ctime: time,
            crtime: time,
            kind: self.kind(),
            perm: if self.entry.folder { 0o500 } else { 0o400 },
            nlink: 1,
            uid: rustix::process::getuid().as_raw(),
            gid: rustix::process::getgid().as_raw(),
            rdev: 0,
            blksize: 128 * 1024,
            flags: 0,
        }
    }
}
