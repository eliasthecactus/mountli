//! The trash of Google Drive.
//!
//! Google lists everything that is in there, also what is only in there because its folder is, and never says in which
//! path something was. Only for shared drives it says when something was deleted.

use std::{
    collections::{BTreeSet, HashMap},
    time::Instant,
};

use futures_util::{StreamExt, TryStreamExt, stream};
use http::{Request, header};
use opendal::Buffer;
use serde_json::{Value, json};

use super::{Back, ENOUGH, SHOWN, Trash, Trashed, fits, known_as};
use crate::{
    Error, Result, documents,
    drive::{AT_ONCE, Drive, FOLDER, GOOGLE, PAGES, address, called, list, nonsense, number, time},
};

const WANTED: &str =
    "id,name,mimeType,size,modifiedTime,trashed,explicitlyTrashed,trashedTime,parents,capabilities/canUntrash";
/// How many folders are looked at to find out where everything was. In most trashes there are only a few.
const FOLDERS: usize = 500;

struct Folder {
    name: String,
    above: Option<String>,
    trashed: bool,
}

/// The folders around what is in the trash, by their numbers.
struct Around {
    /// The folder of the location.
    top: String,
    /// Nothing for one that is not there for this person.
    known: HashMap<String, Option<Folder>>,
}

impl Around {
    async fn new(drive: &Drive) -> Result<Self> {
        let top = match drive.names("").as_slice() {
            [] => drive.google_about("root").await?,
            names => drive.google_item(names, true).await?,
        };
        let top = top["id"].as_str().ok_or_else(nonsense)?.to_owned();
        Ok(Self { top, known: HashMap::new() })
    }

    /// Answers with no if there are too many.
    async fn learn(&mut self, drive: &Drive, folders: impl IntoIterator<Item = String>) -> Result<bool> {
        let mut wanted: BTreeSet<String> = folders.into_iter().collect();
        loop {
            wanted.retain(|id| *id != self.top && !self.known.contains_key(id));
            if wanted.is_empty() || self.known.len() + wanted.len() > FOLDERS {
                return Ok(wanted.is_empty());
            }
            let questions = std::mem::take(&mut wanted).into_iter().map(|id| async move {
                match drive.google_about(&id).await {
                    Ok(found) => Ok((id, Some(found))),
                    Err(Error::Absent) => Ok((id, None)),
                    Err(error) => Err(error),
                }
            });
            let found: Vec<_> = stream::iter(questions).buffer_unordered(AT_ONCE).try_collect().await?;
            for (id, found) in found {
                let folder = match found {
                    Some(found) => Some(Folder {
                        name: found["name"].as_str().ok_or_else(nonsense)?.to_owned(),
                        above: above(&found),
                        trashed: found["trashed"].as_bool().ok_or_else(nonsense)?,
                    }),
                    None => None,
                };
                wanted.extend(folder.as_ref().and_then(|folder| folder.above.clone()));
                self.known.insert(id, folder);
            }
        }
    }

    /// The path from the top of the location. Nothing for a folder that is somewhere else.
    fn path(&self, folder: &str) -> Option<String> {
        let (mut names, mut at) = (Vec::new(), folder);
        while at != self.top {
            let folder = self.known.get(at)?.as_ref()?;
            // Nobody gets out of a circle, and no folder is that deep.
            if names.len() > self.known.len() {
                return None;
            }
            names.push(known_as(&folder.name)?);
            at = folder.above.as_ref()?;
        }
        names.reverse();
        Some(format!("/{}", names.join("/")))
    }

    fn trashed(&self, folder: &str) -> bool {
        self.known.get(folder).and_then(Option::as_ref).is_some_and(|folder| folder.trashed)
    }
}

fn above(item: &Value) -> Option<String> {
    item["parents"].as_array()?.first()?.as_str().map(str::to_owned)
}

/// Whether somebody has deleted this itself, and not only a folder around it, and may take it back.
fn deleted(item: &Value) -> Result<bool> {
    let itself = item["explicitlyTrashed"].as_bool().ok_or_else(nonsense)?;
    Ok(itself && item["capabilities"]["canUntrash"] != json!(false))
}

impl Drive {
    async fn google_about(&self, id: &str) -> Result<Value> {
        let url = address(GOOGLE, &[id], &[("fields", WANTED), ("supportsAllDrives", "true")])?;
        self.ask(Request::get(url.as_str()), Buffer::new()).await
    }

    pub async fn google_trash(&self) -> Result<Trash> {
        let begun = Instant::now();
        let mut around = Around::new(self).await?;
        let fields = format!("nextPageToken,files({WANTED})");
        let (mut items, mut next) = (Vec::new(), None::<String>);
        for _ in 0..PAGES {
            let mut query = vec![
                ("q", "trashed = true"),
                ("orderBy", "modifiedTime desc"),
                ("pageSize", "1000"),
                ("fields", fields.as_str()),
            ];
            query.extend(next.as_deref().map(|next| ("pageToken", next)));
            let url = address(GOOGLE, &[], &query)?;
            let answer = self.ask(Request::get(url.as_str()), Buffer::new()).await?;
            let mut found = Vec::new();
            for item in list(&answer, "files")? {
                if deleted(item)? {
                    found.push(item);
                }
            }
            let complete = around.learn(self, found.iter().filter_map(|item| above(item))).await?;
            for item in found {
                items.extend(self.google_trashed(item, &around)?);
            }
            next = answer["nextPageToken"].as_str().map(str::to_owned);
            if next.is_none() || !complete || items.len() > SHOWN || begun.elapsed() > ENOUGH {
                return Ok(Trash::new(items, next.is_some() || !complete));
            }
        }
        Ok(Trash::new(items, true))
    }

    /// Nothing for something that was not in the folder of this location.
    fn google_trashed(&self, item: &Value, around: &Around) -> Result<Option<Trashed>> {
        let (Some(id), Some(name)) = (item["id"].as_str(), item["name"].as_str()) else { return Err(nonsense()) };
        let place = above(item).and_then(|folder| around.path(&folder));
        let (Some(place), Some(name)) = (place, known_as(name)) else { return Ok(None) };
        let folder = item["mimeType"] == json!(FOLDER);
        Ok(Some(Trashed {
            id: id.to_owned(),
            name: name.to_owned(),
            place,
            folder,
            size: number(&item["size"]).filter(|_| !folder),
            deleted: time(&item["trashedTime"]),
        }))
    }

    pub async fn recover_google(&self, id: &str) -> Result<Back> {
        if !fits(id) {
            return Err(Error::Absent);
        }
        let found = self.google_about(id).await?;
        let Some(folder) = above(&found).filter(|_| deleted(&found).unwrap_or(false)) else {
            return Err(Error::Absent);
        };
        let mut around = Around::new(self).await?;
        if !around.learn(self, [folder.clone()]).await? {
            return Err(nonsense());
        }
        // What was somewhere else is not shown, so it does not come back from here either.
        let item = self.google_trashed(&found, &around)?.ok_or(Error::Absent)?;
        if around.trashed(&folder) {
            return Err(Error::NoFolder);
        }
        // Google would put it next to another one with the same name, and only one of the two could be shown.
        let question = [("q", called(&item.name, &folder)), ("fields", "files(id,mimeType)".to_owned())];
        let question: Vec<_> = question.iter().map(|(name, value)| (*name, value.as_str())).collect();
        let same = self.ask(Request::get(address(GOOGLE, &[], &question)?.as_str()), Buffer::new()).await?;
        if !list(&same, "files")?.is_empty() {
            return Err(Error::Exists);
        }
        let mut change = json!({ "trashed": false });
        if found["name"] != json!(item.name) {
            let document = documents::is_one(&found);
            change["name"] = json!(if document { documents::at_google(&item.name) } else { &item.name });
        }
        let change = change.to_string();
        let url = address(GOOGLE, &[id], &[("fields", WANTED), ("supportsAllDrives", "true")])?;
        let request = Request::patch(url.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_LENGTH, change.len());
        let now = self.ask(request, change.into()).await?;
        if now["trashed"] != json!(false) {
            return Err(Error::Refused("the service did not put it back".to_owned()));
        }
        Ok(Back { place: item.place, name: item.name.clone(), wanted: item.name, folder: item.folder })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_ends_at_the_folder_of_the_location() {
        let folder = |name: &str, above: Option<&str>| {
            Some(Folder { name: name.to_owned(), above: above.map(str::to_owned), trashed: false })
        };
        let known = [
            ("work", folder("Work", Some("top"))),
            ("trip", folder("Trip", Some("work"))),
            ("other", folder("Other", Some("root"))),
            ("root", folder("My Drive", None)),
            ("slash", folder("a/b", Some("top"))),
            ("one", folder("One", Some("two"))),
            ("two", folder("Two", Some("one"))),
            ("gone", None),
        ];
        let known = known.into_iter().map(|(id, folder)| (id.to_owned(), folder)).collect();
        let around = Around { top: "top".to_owned(), known };
        assert_eq!(around.path("trip").as_deref(), Some("/Work/Trip"));
        assert_eq!(around.path("top").as_deref(), Some("/"));
        for outside in ["other", "root", "slash", "one", "gone", "unknown"] {
            assert_eq!(around.path(outside), None, "{outside}");
        }
    }
}
