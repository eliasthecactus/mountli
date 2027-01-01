//! What has to be known after a restart, and is not in the folder itself. It is next to the data of the location, and
//! belongs to one folder.

use std::{
    collections::BTreeSet,
    fs, io,
    path::{Path, PathBuf},
};

use crate::disk;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Memory {
    /// Whether programs may not change anything in the folder.
    pub read_only: bool,
    /// Whether all files are kept on this device.
    pub everything: bool,
    /// The last news that are in the folder.
    pub until: u64,
    /// What cannot be shown at the moment, for example because something else has its name, perhaps with other capital
    /// letters. Nobody may think that a person has deleted it.
    pub hidden: BTreeSet<u64>,
}

fn place(data: &Path) -> PathBuf {
    data.join("windows")
}

impl Memory {
    /// Nothing if the data belong to another folder, even if it was at the same place.
    pub fn read(data: &Path, root: &Path) -> Option<Self> {
        let text = fs::read_to_string(place(data)).ok()?;
        let (folder, rest) = text.split_once('\n')?;
        (folder.parse() == Ok(disk::root(root).ok()??.number)).then(|| Self::parse(rest))?
    }

    pub fn write(&self, data: &Path, root: &Path) -> io::Result<()> {
        let folder = disk::root(root)?.ok_or_else(|| io::Error::other("Windows does not know the folder"))?.number;
        let (path, new) = (place(data), place(data).with_extension("new"));
        fs::write(&new, format!("{folder}\n{}", self.text()))?;
        fs::rename(&new, &path)
    }

    fn text(&self) -> String {
        let hidden: String = self.hidden.iter().map(|id| format!(" {id}")).collect();
        format!("{} {}{hidden}", u8::from(self.read_only) + 2 * u8::from(self.everything), self.until)
    }

    fn parse(text: &str) -> Option<Self> {
        let mut numbers = text.split(' ').map(|number| number.parse::<u64>().ok());
        let (marks, until) = (numbers.next()??, numbers.next()??);
        let (read_only, everything) = (marks & 1 == 1, marks & 2 == 2);
        Some(Self { read_only, everything, until, hidden: numbers.collect::<Option<_>>()? })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_memory_says_the_same_later() {
        for memory in
            [Memory::default(), Memory { read_only: true, everything: true, until: 42, hidden: [3, 7].into() }]
        {
            assert_eq!(Memory::parse(&memory.text()), Some(memory));
        }
        assert_eq!(Memory::parse("1"), None);
        assert_eq!(Memory::parse("0 5 x"), None);
    }
}
