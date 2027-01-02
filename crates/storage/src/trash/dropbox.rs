//! What was deleted at Dropbox.
//!
//! There is no trash, but a list of a folder can contain what was in it earlier. Such an entry has a name and nothing
//! else, so every one of them needs a question of its own. Only files can come back. Whoever wants a whole folder gets
//! its files, one after the other.

use std::{
    collections::{BTreeMap, HashMap},
    ops::Bound::{Excluded, Unbounded},
    time::Instant,
};

use futures_util::{StreamExt, TryStreamExt, stream};
use serde_json::{Value, json};

use super::{Back, ENOUGH, Trash, Trashed, fits, join, known_as};
use crate::{
    Error, Expect, Result,
    drive::{AT_ONCE, Drive, list, nonsense, time},
};

/// So many files are looked at, because each one is a question.
const LOOKS: usize = 500;
/// Of 2,000 entries at most. What is still there comes as well.
const PAGES: usize = 100;

/// A deleted file at its path from the top of the location: the name of its last version, its size, and when it went.
struct Last {
    version: String,
    size: Option<u64>,
    deleted: Value,
}

impl Drive {
    pub async fn dropbox_trash(&self) -> Result<Trash> {
        let begun = Instant::now();
        let (gone, more) = self.dropbox_gone(begun).await?;
        let looks = gone.len().min(LOOKS);
        let more = more || gone.len() > looks;
        let questions = gone.into_iter().take(LOOKS).map(|path| async move {
            match self.dropbox_last(&path).await {
                Ok(last) => Ok(Some((path, last))),
                // A folder, or something that is back.
                Err(Error::Absent) => Ok(None),
                Err(error) => Err(error),
            }
        });
        let end = Box::pin(tokio::time::sleep_until((begun + ENOUGH).into()));
        let found = stream::iter(questions).buffer_unordered(AT_ONCE).take_until(end);
        let found: Vec<_> = found.try_collect().await?;
        let more = more || found.len() < looks;
        if found.is_empty() && looks > 0 {
            return Err(Error::Unreachable("the service takes too long".to_owned()));
        }
        // A folder that Mountli has deleted had another name for a moment. So a file can be there with both.
        let mut items = HashMap::<(String, String), Trashed>::new();
        for (id, last) in found.into_iter().flatten() {
            let Some((place, name)) = former(&id) else { continue };
            let deleted = time(&last.deleted);
            let item =
                Trashed { id, name: name.clone(), place: place.clone(), folder: false, size: last.size, deleted };
            let known = items.entry((place, name)).or_insert_with(|| item.clone());
            if known.deleted < item.deleted {
                *known = item;
            }
        }
        Ok(Trash::new(items.into_values().collect(), more))
    }

    /// The paths of everything that is gone, from the top of the location, without the folders of which something in
    /// them is gone as well. And whether there is more.
    async fn dropbox_gone(&self, begun: Instant) -> Result<(Vec<String>, bool)> {
        let names = self.names("");
        let top = if names.is_empty() { String::new() } else { self.dropbox_path("") };
        let mut gone = BTreeMap::new();
        let question = json!({ "path": top, "recursive": true, "include_deleted": true, "limit": 2000 });
        let mut answer = self.ask_dropbox("list_folder", &question).await?;
        let mut more = true;
        for _ in 0..PAGES {
            for entry in list(&answer, "entries")? {
                let Some(lower) = entry["path_lower"].as_str() else { continue };
                // The list tells a story, and only the last word about a path counts.
                if entry[".tag"].as_str().ok_or_else(nonsense)? == "deleted" {
                    if entry["is_restorable"] != json!(false) {
                        gone.insert(format!("{lower}/"), entry["path_display"].as_str().unwrap_or(lower).to_owned());
                    }
                } else {
                    gone.remove(&format!("{lower}/"));
                }
            }
            more = answer["has_more"].as_bool().ok_or_else(nonsense)?;
            if !more || begun.elapsed() > ENOUGH {
                break;
            }
            let next = answer["cursor"].as_str().ok_or_else(nonsense)?;
            answer = self.ask_dropbox("list_folder/continue", &json!({ "cursor": next })).await?;
        }
        let folder = |path: &String| {
            let next = gone.range::<String, _>((Excluded(path), Unbounded)).next();
            next.is_some_and(|(next, _)| next.starts_with(path))
        };
        let files = gone.iter().filter(|(path, _)| !folder(path));
        // The upper and lower case of the folder itself may be another one than in the settings.
        let inside = files.filter_map(|(_, path)| {
            let names: Vec<_> = path.split('/').filter(|name| !name.is_empty()).skip(names.len()).collect();
            (!names.is_empty()).then(|| format!("/{}", names.join("/")))
        });
        Ok((inside.collect(), more))
    }

    /// The last version of a file that is gone. Something that was only moved is not gone: Dropbox says when something
    /// was deleted, and only then.
    async fn dropbox_last(&self, path: &str) -> Result<Last> {
        let question = json!({ "path": self.dropbox_path(path), "mode": "path", "limit": 1 });
        let answer = self.ask_dropbox("list_revisions", &question).await?;
        let gone = answer["is_deleted"].as_bool().ok_or_else(nonsense)? && answer["server_deleted"].is_string();
        let Some(last) = list(&answer, "entries")?.first().filter(|_| gone) else { return Err(Error::Absent) };
        let version = last["rev"].as_str().ok_or_else(nonsense)?.to_owned();
        Ok(Last { version, size: last["size"].as_u64(), deleted: answer["server_deleted"].clone() })
    }

    pub async fn recover_dropbox(&self, id: &str) -> Result<Back> {
        let Some((place, name)) = former(id) else { return Err(Error::Absent) };
        let path = join(&place, &name);
        // Dropbox would put the old file on top of another one.
        match self.dropbox_about(&path).await {
            Err(Error::Absent) => {}
            Ok(_) => return Err(Error::Exists),
            Err(error) => return Err(error),
        }
        let last = self.dropbox_last(id).await?;
        self.dropbox_folders(&place).await?;
        let question = json!({ "path": self.dropbox_path(&path), "rev": last.version });
        let now = self.ask_dropbox("restore", &question).await.map_err(|error| Expect::Absent.meant(error))?;
        if now["rev"].as_str().is_none() {
            return Err(nonsense());
        }
        Ok(Back { place, name: name.clone(), wanted: name, folder: false })
    }

    async fn dropbox_about(&self, path: &str) -> Result<Value> {
        self.ask_dropbox("get_metadata", &json!({ "path": self.dropbox_path(path) })).await
    }

    /// A folder that is gone cannot come back as a whole, so there is a new one for its files.
    async fn dropbox_folders(&self, place: &str) -> Result<()> {
        let (mut missing, mut at) = (Vec::new(), place);
        // Dropbox says nothing about its own top.
        while !self.names(at).is_empty() {
            match self.dropbox_about(at).await {
                Ok(found) if found[".tag"] == json!("folder") => break,
                Ok(_) => return Err(Error::NoFolder),
                // The folder of the location itself is gone. Nobody makes a new one in silence.
                Err(Error::Absent) if at == "/" => return Err(Error::NoFolder),
                Err(Error::Absent) => missing.push(at),
                Err(error) => return Err(error),
            }
            at = at.rsplit_once('/').map_or("/", |(above, _)| if above.is_empty() { "/" } else { above });
        }
        for folder in missing.into_iter().rev() {
            let question = json!({ "path": self.dropbox_path(folder), "autorename": false });
            match self.ask_dropbox("create_folder_v2", &question).await {
                // Somebody else has just done the same.
                Ok(_) | Err(Error::Changed) => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

/// The folder and the name that people know something by. Nothing for what nobody has ever seen.
fn former(path: &str) -> Option<(String, String)> {
    let names: Vec<_> =
        path.strip_prefix('/')?.split('/').map(|name| known_as(name).filter(|name| fits(name))).collect();
    let names = names.into_iter().collect::<Option<Vec<_>>>()?;
    let (name, above) = names.split_last()?;
    Some((format!("/{}", above.join("/")), (*name).to_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_has_the_names_that_people_know() {
        let former = |path: &str| former(path).map(|(place, name)| format!("{place} {name}"));
        assert_eq!(former("/Letter.txt").as_deref(), Some("/ Letter.txt"));
        assert_eq!(former("/Work/.mountli-away-1-2-3-Trip/a.txt").as_deref(), Some("/Work/Trip a.txt"));
        for other in ["", "/", "Letter.txt", "/a//b", "/../b", "/a/..", "/.mountli-1-2-3"] {
            assert_eq!(former(other), None, "{other}");
        }
    }
}
