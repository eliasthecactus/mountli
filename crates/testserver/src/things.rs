//! Files and folders at Dropbox and Google Drive that can be deleted and come back, built after the documentation of
//! the two. Where a service could do harm, this one does: it takes the same name twice, and puts an old file on top of a
//! new one.

use std::collections::BTreeMap;

use axum::{
    Json,
    body::to_bytes,
    extract::Request,
    http::{Method, StatusCode},
    response::{IntoResponse, Response},
};
use serde_json::{Map, Value, json};

use crate::word;

/// The number of the top folder. Google also calls it `root`.
const TOP: &str = "top";
const FOLDER: &str = "application/vnd.google-apps.folder";
/// Nobody gets everything at once.
const PAGE: usize = 3;

#[derive(Clone)]
struct Thing {
    name: String,
    above: String,
    /// A folder has none.
    text: Option<String>,
    /// How Google calls it, if it is no file.
    kind: Option<String>,
    modified: u64,
    /// When somebody has deleted this itself, and not only a folder around it.
    gone: Option<u64>,
    /// Whether this person may bring it back.
    mine: bool,
}

impl Thing {
    fn mime(&self) -> &str {
        let usual = if self.text.is_some() { "text/plain" } else { FOLDER };
        self.kind.as_deref().unwrap_or(usual)
    }
}

#[derive(Default)]
pub(crate) struct Things {
    all: BTreeMap<String, Thing>,
    clock: u64,
    /// What was at these paths is somewhere else now. Dropbox still knows them.
    moved: Vec<(String, String)>,
}

/// What Dropbox says when something is wrong.
type Problem = &'static str;

/// A question to one of the two, taken apart.
pub(crate) struct Question {
    change: bool,
    path: String,
    query: String,
    body: Value,
}

impl Question {
    pub async fn new(request: Request) -> Self {
        let (about, body) = request.into_parts();
        // The question is in a header if the answer is the content of a file.
        let header = about.headers.get("dropbox-api-arg").map(|value| value.as_bytes().to_vec());
        let body = header.unwrap_or(to_bytes(body, usize::MAX).await.unwrap_or_default().to_vec());
        Self {
            change: about.method == Method::PATCH,
            path: about.uri.path().to_owned(),
            query: about.uri.query().unwrap_or_default().to_owned(),
            body: serde_json::from_slice(&body).unwrap_or_default(),
        }
    }
}

fn time(clock: u64) -> String {
    format!("2026-12-31T12:{:02}:{:02}Z", clock / 60, clock % 60)
}

fn ways(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').filter(|name| !name.is_empty())
}

impl Things {
    pub fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    pub fn answer(&mut self, question: &Question) -> Response {
        let nothing = || StatusCode::NOT_FOUND.into_response();
        let json = |answer: Option<Value>| answer.map_or_else(nothing, |answer| Json(answer).into_response());
        if let Some(call) = question.path.strip_prefix("/2/files/") {
            if call == "download" {
                let id = self.find(question.body["path"].as_str().unwrap_or_default());
                return id.and_then(|id| self.text(&id)).map_or_else(nothing, IntoResponse::into_response);
            }
            return match self.dropbox_call(call, &question.body) {
                Ok(answer) => Json(answer).into_response(),
                Err(why) => (StatusCode::CONFLICT, json!({ "error_summary": why }).to_string()).into_response(),
            };
        }
        let fields = word(&question.query, "fields");
        match question.path.strip_prefix("/drive/v3/files") {
            Some("") => {
                let from = word(&question.query, "pageToken").parse().unwrap_or_default();
                json(Some(self.google_list(&word(&question.query, "q"), &fields, from)))
            }
            Some(id) if question.change => {
                let above = word(&question.query, "addParents");
                json(self.google_change(&id[1..], &question.body, &above, &fields))
            }
            Some(id) if question.query.contains("alt=media") => {
                let document = self.all.get(&id[1..]).is_some_and(|thing| thing.kind.is_some());
                let why = json!({ "error": { "code": 403, "errors": [{ "reason": "fileNotDownloadable" }] } });
                match self.text(&id[1..]) {
                    None if document => (StatusCode::FORBIDDEN, Json(why)).into_response(),
                    text => text.map_or_else(nothing, IntoResponse::into_response),
                }
            }
            Some(id) => json(self.google_about(&id[1..], &fields)),
            None => nothing(),
        }
    }

    fn text(&self, id: &str) -> Option<String> {
        self.all.get(id)?.text.clone()
    }

    fn tick(&mut self) -> u64 {
        self.clock += 1;
        self.clock
    }

    fn add(&mut self, above: &str, name: &str, text: Option<String>) -> String {
        let modified = self.tick();
        let id = format!("n{modified:08}");
        let (name, above) = (name.to_owned(), above.to_owned());
        let thing = Thing { name, above, text, kind: None, modified, gone: None, mine: true };
        self.all.insert(id.clone(), thing);
        id
    }

    fn trashed(&self, id: &str) -> bool {
        self.all.get(id).is_some_and(|thing| thing.gone.is_some() || self.trashed(&thing.above))
    }

    fn child(&self, above: &str, name: &str) -> Option<String> {
        let same = |thing: &Thing| thing.above == above && thing.name.to_lowercase() == name.to_lowercase();
        let found = self.all.iter().filter(|(id, thing)| same(thing) && !self.trashed(id));
        found.max_by_key(|(_, thing)| thing.modified).map(|(id, _)| id.clone())
    }

    fn find(&self, path: &str) -> Option<String> {
        ways(path).try_fold(TOP.to_owned(), |above, name| self.child(&above, name))
    }

    /// Nothing for what is in the folder of somebody else.
    fn path(&self, id: &str) -> Option<String> {
        let thing = self.all.get(id)?;
        let above = if thing.above == TOP { String::new() } else { self.path(&thing.above)? };
        Some(format!("{above}/{}", thing.name))
    }

    /// With the folders on the way.
    pub fn put(&mut self, path: &str, text: Option<&str>) -> String {
        let mut names: Vec<_> = ways(path).collect();
        let name = names.pop().unwrap_or_default();
        let above = names.into_iter().fold(TOP.to_owned(), |above, name| {
            self.child(&above, name).unwrap_or_else(|| self.add(&above, name, None))
        });
        self.add(&above, name, text.map(str::to_owned))
    }

    /// At Google, such as a `document`. Nobody can read it as a file.
    pub fn put_document(&mut self, path: &str, kind: &str) -> String {
        let id = self.put(path, None);
        self.all.get_mut(&id).expect("the new one").kind = Some(format!("application/vnd.google-apps.{kind}"));
        id
    }

    pub fn throw_away(&mut self, path: &str) -> String {
        let now = self.tick();
        let id = self.find(path).unwrap_or_default();
        self.all.get_mut(&id).expect("something to delete").gone = Some(now);
        id
    }

    /// Somebody else owns it, or the folder around it is none of the business of this person.
    pub fn give_away(&mut self, id: &str, folder: bool) {
        let thing = self.all.get_mut(id).expect("something to give away");
        if folder {
            "nobody".clone_into(&mut thing.above);
        } else {
            thing.mine = false;
        }
    }

    /// Everything that is not in the trash, with its text.
    pub fn there(&self) -> BTreeMap<String, Option<String>> {
        let there = self.all.iter().filter(|(id, _)| !self.trashed(id));
        there.filter_map(|(id, thing)| Some((self.path(id)?, thing.text.clone()))).collect()
    }

    /// How many there are, with those in the trash.
    pub fn count(&self) -> usize {
        self.all.len()
    }

    fn google(&self, id: &str, fields: &str) -> Option<Value> {
        let thing = self.all.get(id);
        let all = match thing {
            None if id == TOP => json!({
                "id": TOP, "name": "My Drive", "mimeType": FOLDER, "trashed": false, "explicitlyTrashed": false,
                "capabilities": { "canUntrash": false },
            }),
            None => return None,
            Some(thing) => {
                let mut all = json!({
                    "id": id, "name": thing.name, "modifiedTime": time(thing.modified), "trashed": self.trashed(id),
                    "mimeType": thing.mime(),
                    "explicitlyTrashed": thing.gone.is_some(), "capabilities": { "canUntrash": thing.mine },
                    "parents": [thing.above],
                });
                if let Some(text) = &thing.text {
                    all["size"] = json!(text.len().to_string());
                    all["headRevisionId"] = json!(format!("r{}", thing.modified));
                }
                all
            }
        };
        // Google only says what somebody asks for.
        let fields = if fields.is_empty() { "id,name,mimeType" } else { fields };
        let wanted = fields.split(',').map(|field| field.split('/').next().unwrap_or(field));
        let wanted = wanted.filter_map(|field| Some((field.to_owned(), all.get(field)?.clone())));
        Some(Value::Object(wanted.collect::<Map<_, _>>()))
    }

    fn google_about(&self, id: &str, fields: &str) -> Option<Value> {
        self.google(if id == "root" { TOP } else { id }, fields)
    }

    fn google_list(&self, question: &str, fields: &str, from: usize) -> Value {
        let part = |before: &str, after: &str| {
            let (_, rest) = question.split_once(before)?;
            rest.split_once(after).map(|(part, _)| part.replace(r"\'", "'").replace(r"\\", r"\"))
        };
        // Either a file with this name, or a document with another one.
        let either = part("(name = '", "' or (").zip(part(" or (name = '", "' and mimeType = '"));
        let kind = part("' and mimeType = '", "'))");
        let name = part("name = '", "' and ").filter(|_| either.is_none());
        let question = question.split_once(")) and ").map_or(question, |(_, rest)| rest);
        let places: Vec<_> = question.split(" in parents").filter_map(|text| text.rsplit('\'').nth(1)).collect();
        let places: Vec<_> = places.into_iter().map(|id| if id == "root" { TOP } else { id }).collect();
        let fits = |id: &str, thing: &Thing| {
            name.as_ref().is_none_or(|name| *name == thing.name)
                && either.as_ref().is_none_or(|(file, document)| {
                    *file == thing.name || (*document == thing.name && kind == thing.kind)
                })
                && (!question.contains(" in parents") || places.contains(&thing.above.as_str()))
                && question.contains(&format!("trashed = {}", self.trashed(id)))
                && !(question.contains("mimeType = ") && thing.mime() != FOLDER)
                && !(question.contains("mimeType != ") && thing.mime() == FOLDER)
        };
        let mut found: Vec<_> = self.all.iter().filter(|(id, thing)| fits(id, thing)).collect();
        found.sort_by_key(|(_, thing)| std::cmp::Reverse(thing.modified));
        let fields = fields.split_once("files(").map_or("", |(_, fields)| fields.trim_end_matches(')'));
        let page: Vec<_> = found.iter().skip(from).take(PAGE).filter_map(|(id, _)| self.google(id, fields)).collect();
        let mut answer = json!({ "files": page });
        if found.len() > from + PAGE {
            answer["nextPageToken"] = json!((from + PAGE).to_string());
        }
        answer
    }

    fn google_change(&mut self, id: &str, change: &Value, above: &str, fields: &str) -> Option<Value> {
        let now = self.tick();
        let thing = self.all.get_mut(id)?;
        match change["trashed"].as_bool() {
            Some(true) => thing.gone = Some(now),
            Some(false) => thing.gone = None,
            None => {}
        }
        if let Some(name) = change["name"].as_str() {
            name.clone_into(&mut thing.name);
        }
        if !above.is_empty() {
            above.clone_into(&mut thing.above);
        }
        self.google(id, fields)
    }

    fn dropbox(&self, id: &str) -> Option<Value> {
        let (thing, path) = (self.all.get(id)?, self.path(id)?);
        let mut about = json!({
            ".tag": "folder", "id": format!("id:{id}"), "name": thing.name, "path_display": path,
            "path_lower": path.to_lowercase(),
        });
        if let Some(text) = &thing.text {
            about[".tag"] = json!("file");
            about["size"] = json!(text.len());
            about["rev"] = json!(format!("{id:0>9}"));
            about["client_modified"] = json!(time(thing.modified));
            about["server_modified"] = json!(time(thing.modified));
        }
        Some(about)
    }

    fn dropbox_call(&mut self, call: &str, question: &Value) -> Result<Value, Problem> {
        let path = question["path"].as_str().unwrap_or_default();
        match call {
            "list_folder" | "list_folder/continue" => self.dropbox_list(question),
            "get_metadata" if path.trim_matches('/').is_empty() => Err("path/malformed_path/.."),
            "get_metadata" => self.find(path).and_then(|id| self.dropbox(&id)).ok_or("path/not_found/.."),
            "create_folder_v2" => {
                if self.find(path).is_some() {
                    return Err("path/conflict/folder/..");
                }
                let id = self.put(path, None);
                Ok(json!({ "metadata": self.dropbox(&id) }))
            }
            "delete_v2" => {
                self.find(path).ok_or("path_lookup/not_found/..")?;
                let id = self.throw_away(path);
                Ok(json!({ "metadata": self.dropbox(&id) }))
            }
            "move_v2" => {
                let (from, to) = (question["from_path"].as_str(), question["to_path"].as_str());
                let (from, to) = (from.unwrap_or_default(), to.unwrap_or_default());
                let id = self.find(from).ok_or("from_lookup/not_found/..")?;
                if self.find(to).is_some() {
                    return Err("to/conflict/file/..");
                }
                let inside = self.all.keys().filter_map(|other| Some((self.path(other)?, other.clone())));
                // Upper and lower case is the same there.
                let start = format!("{}/", from.to_lowercase());
                let inside = inside.filter(|(path, other)| {
                    !self.trashed(other) && format!("{}/", path.to_lowercase()).starts_with(&start)
                });
                let inside: Vec<_> = inside.collect();
                self.moved.extend(inside);
                let (above, name) = to.rsplit_once('/').unwrap_or_default();
                let above = self.find(above).ok_or("to/not_found/..")?;
                let thing = self.all.get_mut(&id).ok_or("from_lookup/not_found/..")?;
                (thing.above, thing.name) = (above, name.to_owned());
                Ok(json!({ "metadata": self.dropbox(&id) }))
            }
            "list_revisions" => self.dropbox_versions(path),
            "restore" => self.dropbox_restore(path, question["rev"].as_str().unwrap_or_default()),
            _ => Err("other/.."),
        }
    }

    fn dropbox_list(&self, question: &Value) -> Result<Value, Problem> {
        // The question comes back with the next part, and what was already said.
        let mut question = question.clone();
        if let Some(cursor) = question["cursor"].as_str() {
            question = serde_json::from_str(cursor).map_err(|_| "reset/..")?;
        }
        let path = question["path"].as_str().unwrap_or_default();
        let top = self.find(path).ok_or("path/not_found/..")?;
        let top = if top == TOP { String::new() } else { self.path(&top).ok_or("path/not_found/..")? };
        let (deep, old) = (question["recursive"] == json!(true), question["include_deleted"] == json!(true));
        let gone = |path: &str| {
            let name = path.rsplit('/').next().unwrap_or_default();
            json!({ ".tag": "deleted", "name": name, "path_display": path, "path_lower": path.to_lowercase() })
        };
        let now = self.all.keys().filter_map(|id| {
            let path = self.path(id)?;
            if self.trashed(id) { old.then(|| (gone(&path), path)) } else { Some((self.dropbox(id)?, path)) }
        });
        let moved = self.moved.iter().filter(|(path, _)| old && self.find(path).is_none());
        let all = moved.map(|(path, _)| (gone(path), path.clone())).chain(now);
        let inside = all.filter(|(_, path)| {
            let rest = path.strip_prefix(&top).and_then(|rest| rest.strip_prefix('/'));
            rest.is_some_and(|rest| deep || !rest.contains('/'))
        });
        // A path that is there again is said last.
        let mut inside: Vec<_> = inside.map(|(entry, _)| entry).collect();
        inside.sort_by_key(|entry| entry[".tag"] != json!("deleted"));
        let from = question["from"].as_u64().unwrap_or_default() as usize;
        let page: Vec<_> = inside.iter().skip(from).take(PAGE).cloned().collect();
        question["from"] = json!(from + PAGE);
        Ok(json!({ "entries": page, "cursor": question.to_string(), "has_more": inside.len() > from + PAGE }))
    }

    fn dropbox_versions(&self, path: &str) -> Result<Value, Problem> {
        let now = self.find(path);
        let same = |id: &String| self.path(id).is_some_and(|other| other.to_lowercase() == path.to_lowercase());
        let gone = || self.all.keys().filter(|id| self.trashed(id) && same(id)).max_by_key(|id| self.when(id)).cloned();
        let moved = || self.moved.iter().rfind(|(old, _)| old.to_lowercase() == path.to_lowercase());
        let (id, when) = match (now, gone(), moved()) {
            (Some(id), ..) => (id, None),
            (_, Some(id), _) => (id.clone(), Some(json!(self.when(&id).map(time)))),
            // Gone as well, but nobody has deleted it.
            (.., Some((_, id))) => (id.clone(), Some(Value::Null)),
            _ => return Err("path/not_found/.."),
        };
        if self.all[&id].text.is_none() {
            return Err("path/not_file/..");
        }
        Ok(json!({
            "is_deleted": when.is_some(), "server_deleted": when.unwrap_or_default(), "entries": [self.dropbox(&id)],
            "has_more": false,
        }))
    }

    /// When it went, or the folder around it.
    fn when(&self, id: &str) -> Option<u64> {
        let thing = self.all.get(id)?;
        thing.gone.or_else(|| self.when(&thing.above))
    }

    fn dropbox_restore(&mut self, path: &str, version: &str) -> Result<Value, Problem> {
        let id = version.trim_start_matches('0').to_owned();
        let text = self.all.get(&id).ok_or("invalid_revision/..")?.text.clone();
        let (above, name) = path.rsplit_once('/').unwrap_or_default();
        let above = self.find(above).ok_or("path_write/no_write_permission/..")?;
        let modified = self.tick();
        if let Some(there) = self.find(path) {
            self.all.get_mut(&there).ok_or("other/..")?.text = text;
            return Ok(self.dropbox(&there).unwrap_or_default());
        }
        self.all.remove(&id);
        let id = format!("n{modified:08}");
        let thing = Thing { name: name.to_owned(), above, text, kind: None, modified, gone: None, mine: true };
        self.all.insert(id.clone(), thing);
        Ok(self.dropbox(&id).unwrap_or_default())
    }
}
