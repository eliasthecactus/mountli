//! What is in the folder right now, as far as both sides have agreed on it.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
};

use mountli_files::Files;

use crate::disk::Note;

#[derive(Clone, Debug)]
pub struct Seen {
    pub note: Note,
    pub folder: bool,
    /// For a folder: Windows has all of its names, and never asks for them again.
    pub filled: bool,
}

#[derive(Default)]
pub struct Index {
    items: HashMap<u64, Seen>,
    /// By folder and name. For Windows, capital and small letters are the same.
    places: BTreeMap<(u64, String), u64>,
    filled: bool,
    /// The whole folder is kept on this device. It has no entry that could say so.
    pub kept: bool,
}

fn place(note: &Note) -> (u64, String) {
    (note.parent, note.name.to_lowercase())
}

impl Index {
    pub fn get(&self, id: u64) -> Option<&Seen> {
        self.items.get(&id)
    }

    pub fn at(&self, folder: u64, name: &str) -> Option<u64> {
        self.places.get(&(folder, name.to_lowercase())).copied()
    }

    pub fn set(&mut self, note: Note, folder: bool) {
        let filled = self.items.get(&note.id).is_some_and(|seen| seen.filled);
        self.release(note.id);
        self.places.insert(place(&note), note.id);
        self.items.insert(note.id, Seen { note, folder, filled });
    }

    fn release(&mut self, id: u64) {
        if let Some(seen) = self.items.get(&id) {
            let place = place(&seen.note);
            // By now, somebody else may be there.
            if self.places.get(&place) == Some(&id) {
                self.places.remove(&place);
            }
        }
    }

    /// Together with everything in it.
    pub fn remove(&mut self, id: u64) {
        for child in self.children(id) {
            self.remove(child);
        }
        self.release(id);
        self.items.remove(&id);
    }

    pub fn children(&self, folder: u64) -> Vec<u64> {
        let all = (folder, String::new())..(folder + 1, String::new());
        self.places.range(all).map(|(_, id)| *id).collect()
    }

    pub fn is_filled(&self, folder: u64) -> bool {
        if folder == Files::ROOT { self.filled } else { self.items.get(&folder).is_some_and(|seen| seen.filled) }
    }

    pub fn fill(&mut self, folder: u64) {
        if folder == Files::ROOT {
            self.filled = true;
        } else if let Some(seen) = self.items.get_mut(&folder) {
            seen.filled = true;
        }
    }

    /// From the top of the location. `None` if it is not in the folder.
    pub fn path(&self, id: u64) -> Option<PathBuf> {
        let (mut names, mut at) = (Vec::new(), id);
        while at != Files::ROOT {
            let note = &self.items.get(&at)?.note;
            names.push(note.name.as_str());
            at = note.parent;
            if names.len() > 1_000 {
                return None;
            }
        }
        Some(names.iter().rev().collect())
    }

    /// Whether a folder above is kept on this device.
    pub fn is_kept_above(&self, id: u64) -> bool {
        let mut at = id;
        for _ in 0..1_000 {
            let Some(above) = self.items.get(&at).map(|seen| seen.note.parent) else { break };
            if self.items.get(&above).is_some_and(|seen| seen.note.kept) {
                return true;
            }
            at = above;
        }
        self.kept
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: u64, parent: u64, name: &str) -> Note {
        Note { id, edition: 1, parent, kept: false, size: 0, modified: 0, name: name.to_owned() }
    }

    #[test]
    fn everything_has_one_place() {
        let mut index = Index::default();
        index.set(note(2, Files::ROOT, "Plans"), true);
        index.set(note(3, 2, "Letter.txt"), false);
        index.set(note(4, 2, "Other.txt"), false);
        assert_eq!(index.path(3).unwrap(), PathBuf::from("Plans").join("Letter.txt"));
        assert_eq!(index.at(2, "letter.TXT"), Some(3));

        // One takes the place of another, which then moves on.
        index.set(note(4, 2, "Letter.txt"), false);
        index.set(note(3, Files::ROOT, "Letter.txt"), false);
        assert_eq!((index.at(2, "Letter.txt"), index.at(Files::ROOT, "Letter.txt")), (Some(4), Some(3)));
        assert_eq!(index.at(2, "Other.txt"), None);
        index.remove(2);
        assert!(index.get(4).is_none() && index.get(3).is_some());
        assert_eq!(index.children(Files::ROOT), [3]);
    }
}
