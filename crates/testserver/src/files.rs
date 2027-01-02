//! What is on the server: invented files, and everything that somebody has changed since.

use std::{
    collections::BTreeMap,
    fmt::Write,
    time::{SystemTime, UNIX_EPOCH},
};

use bytes::Bytes;

use crate::content;

#[derive(Clone)]
pub enum Content {
    /// Follows from this name, also after the file was moved.
    Invented(String),
    Given(Bytes),
}

#[derive(Clone)]
pub struct File {
    pub size: u64,
    pub content: Content,
    /// Goes up with every change on the whole server.
    pub version: u64,
    /// Seconds since 1970.
    pub modified: u64,
    /// The server only promises that two versions with the same mark are about the same.
    pub weak: bool,
    /// Stays the same for a new version, and when the file moves.
    pub number: u64,
    /// Goes up when somebody uploads it, and with nothing else.
    pub uploaded: u64,
}

impl File {
    pub fn mark(&self) -> String {
        format!("{}\"{}-{}\"", if self.weak { "W/" } else { "" }, self.version, self.size)
    }

    pub fn part(&self, start: u64, count: usize) -> Bytes {
        match &self.content {
            Content::Invented(name) => {
                let mut piece = vec![0; count];
                content::fill(name, start, &mut piece);
                piece.into()
            }
            Content::Given(bytes) => bytes.slice(start as usize..start as usize + count),
        }
    }
}

/// `None` is a folder.
pub type Node = Option<File>;

/// 31.12.2026, 12.00 in world time.
const INVENTED: u64 = 1_798_718_400;
/// Everything below the folder of an account has a history.
const ACCOUNTS: &str = "/remote.php/dav/files/";
const VERSIONS: &str = "/remote.php/dav/versions";
pub const TRASH: &str = "/remote.php/dav/trashbin/";

/// What a Nextcloud remembers about something in the trash.
#[derive(Clone)]
pub struct Old {
    pub name: String,
    /// From the top of the account.
    pub location: String,
    /// Seconds since 1970.
    pub deleted: u64,
}

pub struct Files {
    nodes: BTreeMap<String, Node>,
    version: u64,
    pub weak: bool,
    /// The numbers of the folders. Those of files are in the files.
    numbers: BTreeMap<String, u64>,
    /// By the path in the trash.
    old: BTreeMap<String, Old>,
    pub no_trash: bool,
}

impl Files {
    pub fn new() -> Self {
        let node = |item: content::Item| {
            let content = Content::Invented(item.path.clone());
            (
                item.path,
                item.size.map(|size| File {
                    size,
                    content,
                    version: 1,
                    modified: INVENTED,
                    weak: false,
                    number: 1,
                    uploaded: 1,
                }),
            )
        };
        let mut nodes: BTreeMap<_, _> = content::items().into_iter().map(node).collect();
        nodes.insert("/".to_owned(), None);
        Self { nodes, ..Self::empty() }
    }

    pub fn empty() -> Self {
        Self {
            nodes: BTreeMap::from([("/".to_owned(), None)]),
            version: 1,
            weak: false,
            numbers: BTreeMap::new(),
            old: BTreeMap::new(),
            no_trash: false,
        }
    }

    pub fn get(&self, path: &str) -> Option<&Node> {
        static FOLDER: Node = None;
        // Everybody with files has a trash, even if nothing was ever deleted.
        let account = path.strip_prefix(TRASH).and_then(|rest| rest.strip_suffix("/trash"));
        let empty = account.is_some_and(|name| !self.no_trash && self.nodes.contains_key(&format!("{ACCOUNTS}{name}")));
        self.nodes.get(path).or_else(|| empty.then_some(&FOLDER))
    }

    pub fn old(&self, path: &str) -> Option<&Old> {
        self.old.get(path)
    }

    pub fn number(&self, path: &str) -> Option<u64> {
        match self.nodes.get(path)? {
            Some(file) => Some(file.number),
            None => self.numbers.get(path).copied(),
        }
    }

    pub fn get_mut(&mut self, path: &str) -> Option<&mut Node> {
        self.nodes.get_mut(path)
    }

    /// Whether the folder that this belongs into exists.
    pub fn has_parent(&self, path: &str) -> bool {
        let parent = path.rsplit_once('/').map_or("/", |(parent, _)| if parent.is_empty() { "/" } else { parent });
        matches!(self.nodes.get(parent), Some(None))
    }

    pub fn children(&self, folder: &str) -> impl Iterator<Item = (&String, &Node)> {
        let start = if folder == "/" { "/".to_owned() } else { format!("{folder}/") };
        let range = self.nodes.range(start.clone()..).take_while({
            let start = start.clone();
            move |(path, _)| path.starts_with(&start)
        });
        range.filter(move |(path, _)| path.len() > start.len() && !path[start.len()..].contains('/'))
    }

    /// Of a file, or of everything in a folder.
    pub fn size(&self, path: &str) -> u64 {
        let inside = format!("{path}/");
        let all = self.nodes.iter().filter(|(key, _)| *key == path || key.starts_with(&inside));
        all.filter_map(|(_, node)| Some(node.as_ref()?.size)).sum()
    }

    pub fn put(&mut self, path: &str, content: Bytes, modified: Option<u64>) -> &File {
        self.version += 1;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let number = self.nodes.get(path).and_then(|node| Some(node.as_ref()?.number)).unwrap_or(self.version);
        let mut file = File {
            size: content.len() as u64,
            content: Content::Given(content),
            version: self.version,
            weak: self.weak,
            modified: modified.unwrap_or(now),
            number,
            uploaded: self.version,
        };
        self.remember(path, &mut file);
        self.nodes.insert(path.to_owned(), Some(file));
        self.nodes[path].as_ref().expect("a file that was just stored")
    }

    /// As in a Nextcloud, every version is also in a second tree, and its name there is its time.
    fn remember(&mut self, path: &str, file: &mut File) {
        let Some((account, _)) = path.strip_prefix(ACCOUNTS).and_then(|rest| rest.split_once('/')) else { return };
        let mut folder = VERSIONS.to_owned();
        for name in [account, "versions", &file.number.to_string()] {
            let _ = write!(folder, "/{name}");
            self.nodes.insert(folder.clone(), None);
        }
        while self.nodes.contains_key(&format!("{folder}/{}", file.modified)) {
            file.modified += 1;
        }
        self.nodes.insert(format!("{folder}/{}", file.modified), Some(file.clone()));
    }

    /// As in a Nextcloud: whoever locks a file or gives it back changes its mark, and nothing else of it.
    pub fn touch(&mut self, path: &str) {
        if !path.starts_with(ACCOUNTS) {
            return;
        }
        self.version += 1;
        if let Some(Some(file)) = self.nodes.get_mut(path) {
            file.version = self.version;
        }
    }

    /// Another number after everything that happens.
    pub fn changes(&self) -> u64 {
        self.version
    }

    pub fn create_folder(&mut self, path: &str) {
        self.version += 1;
        self.numbers.insert(path.to_owned(), self.version);
        self.nodes.insert(path.to_owned(), None);
    }

    /// With everything in it.
    fn take(&mut self, path: &str) -> Vec<(String, Node)> {
        let inside = format!("{path}/");
        let found =
            self.nodes.keys().filter(|key| *key == path || key.starts_with(&inside)).cloned().collect::<Vec<_>>();
        found.into_iter().filter_map(|key| self.nodes.remove_entry(&key)).collect()
    }

    pub fn remove(&mut self, path: &str) {
        self.version += 1;
        self.take(path);
    }

    /// Into the trash, if there is one.
    pub fn throw_away(&mut self, path: &str) {
        let found = path.strip_prefix(ACCOUNTS).and_then(|rest| rest.split_once('/'));
        let Some((account, location)) = found.filter(|_| !self.no_trash && self.nodes.contains_key(path)) else {
            return self.remove(path);
        };
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        // No two at the same time, so that a test knows which one is newer.
        let deleted = self.old.values().map(|old| old.deleted + 1).max().unwrap_or_default().max(now);
        let name = location.rsplit('/').next().unwrap_or(location).to_owned();
        let place = format!("{TRASH}{account}/trash/{name}.d{deleted}");
        let old = Old { name, location: location.to_owned(), deleted };
        self.rename(path, &place);
        self.old.insert(place, old);
    }

    /// As a Nextcloud does it: to the top of the account if the folder is gone, and with another name if somebody else
    /// has this one.
    pub fn restore(&mut self, path: &str) {
        let Some(old) = self.old.remove(path) else { return };
        let account = path[TRASH.len()..].split('/').next().unwrap_or_default().to_owned();
        let top = format!("{ACCOUNTS}{account}");
        let folder = old.location.rsplit_once('/').map(|(folder, _)| format!("{top}/{folder}"));
        let folder = folder.filter(|folder| matches!(self.nodes.get(folder), Some(None))).unwrap_or(top);
        let (stem, end) = old.name.rsplit_once('.').unwrap_or((&old.name, ""));
        let end = if end.is_empty() { String::new() } else { format!(".{end}") };
        let others = (1..).map(|count| match count {
            1 => format!("{folder}/{stem} (restored){end}"),
            count => format!("{folder}/{stem} (restored {count}){end}"),
        });
        let mut names = std::iter::once(format!("{folder}/{}", old.name)).chain(others);
        if let Some(free) = names.find(|name| !self.nodes.contains_key(name)) {
            self.rename(path, &free);
        }
    }

    pub fn rename(&mut self, from: &str, to: &str) {
        self.version += 1;
        for (path, node) in self.take(from) {
            let new = format!("{to}{}", &path[from.len()..]);
            if let Some(number) = self.numbers.remove(&path) {
                self.numbers.insert(new.clone(), number);
            }
            self.nodes.insert(new, node);
        }
    }

    /// Every path with the content of its file, for a comparison at the end of a test.
    pub fn all(&self) -> BTreeMap<String, Option<Bytes>> {
        let content = |node: &Node| node.as_ref().map(|file| file.part(0, file.size as usize));
        self.nodes.iter().filter(|(path, _)| *path != "/").map(|(path, node)| (path.clone(), content(node))).collect()
    }
}
