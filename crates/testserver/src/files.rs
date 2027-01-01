//! What is on the server: invented files, and everything that somebody has changed since.

use std::{
    collections::BTreeMap,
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

pub struct Files {
    nodes: BTreeMap<String, Node>,
    version: u64,
    pub weak: bool,
}

impl Files {
    pub fn new() -> Self {
        let node = |item: content::Item| {
            let content = Content::Invented(item.path.clone());
            (item.path, item.size.map(|size| File { size, content, version: 1, modified: INVENTED, weak: false }))
        };
        let mut nodes: BTreeMap<_, _> = content::items().into_iter().map(node).collect();
        nodes.insert("/".to_owned(), None);
        Self { nodes, version: 1, weak: false }
    }

    pub fn empty() -> Self {
        Self { nodes: BTreeMap::from([("/".to_owned(), None)]), version: 1, weak: false }
    }

    pub fn get(&self, path: &str) -> Option<&Node> {
        self.nodes.get(path)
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

    pub fn put(&mut self, path: &str, content: Bytes, modified: Option<u64>) -> &File {
        self.version += 1;
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let file = File {
            size: content.len() as u64,
            content: Content::Given(content),
            version: self.version,
            weak: self.weak,
            modified: modified.unwrap_or(now),
        };
        self.nodes.insert(path.to_owned(), Some(file));
        self.nodes[path].as_ref().expect("a file that was just stored")
    }

    pub fn create_folder(&mut self, path: &str) {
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
        self.take(path);
    }

    pub fn rename(&mut self, from: &str, to: &str) {
        self.version += 1;
        for (path, node) in self.take(from) {
            self.nodes.insert(format!("{to}{}", &path[from.len()..]), node);
        }
    }

    /// Every path with the content of its file, for a comparison at the end of a test.
    pub fn all(&self) -> BTreeMap<String, Option<Bytes>> {
        let content = |node: &Node| node.as_ref().map(|file| file.part(0, file.size as usize));
        self.nodes.iter().filter(|(path, _)| *path != "/").map(|(path, node)| (path.clone(), content(node))).collect()
    }
}
