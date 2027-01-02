//! Some services have things between the files that are none: a notebook of OneNote, a shortcut to the folder of somebody
//! else. Nobody can read or write them as a file, and one of them is enough to make `OpenDAL` give up a whole folder of
//! `OneDrive`. So they are taken out of a list before it is read. Documents of Google become small pages.

use percent_encoding::percent_decode_str;
use reqwest::Url;
use serde_json::{Map, Value, json};

use crate::documents;

/// Whether the answer to this question is a list, or says something about one item.
pub fn concerns(url: &Url) -> bool {
    let path = url.path();
    if path.ends_with("/root/delta") {
        // The news are only counted, and a deleted file is neither a file nor a folder.
        return false;
    }
    path.ends_with("/v3/files")
        || documents::about_one(url)
        || path.contains("/files/list_folder")
        // Content and versions are behind the number of an item, or behind a colon, which no name can have.
        || in_onedrive(path).is_some_and(|rest| !rest.starts_with("items/") && !rest.ends_with(":/content"))
}

/// The own OneDrive, or a library with a number.
fn in_onedrive(path: &str) -> Option<&str> {
    let path = path.strip_prefix("/v1.0/")?;
    path.strip_prefix("me/drive/").or_else(|| Some(path.strip_prefix("drives/")?.split_once('/')?.1))
}

/// `None` if nothing has to change, or if this is something else.
pub fn only_files(answer: &[u8]) -> Option<Vec<u8>> {
    let mut answer: Map<String, Value> = serde_json::from_slice(answer).ok()?;
    if let Some(Value::Array(items)) = answer.get_mut("value") {
        items.retain(|item| item.get("file").or_else(|| item.get("folder")).is_some());
        items.iter_mut().filter_map(Value::as_object_mut).for_each(complete);
    } else if let Some(Value::Array(items)) = answer.get_mut("files") {
        items.retain_mut(|item| item.as_object_mut().is_some_and(documents::show));
    } else if let Some(Value::Array(items)) = answer.get_mut("entries") {
        items.retain(|item| item["is_downloadable"] != json!(false));
    } else if answer.contains_key("parentReference") {
        // Somebody asks for exactly this name, so it must not look free.
        if !answer.contains_key("folder") {
            answer.entry("file").or_insert_with(|| json!({}));
        }
        complete(&mut answer);
    } else if answer.contains_key("mimeType") {
        documents::show(&mut answer);
    } else {
        return None;
    }
    serde_json::to_vec(&answer).ok()
}

/// What `OpenDAL` needs of an item in `OneDrive`, and what Microsoft does not promise.
fn complete(item: &mut Map<String, Value>) {
    if let Some(Value::Object(file)) = item.get_mut("file") {
        file.entry("mimeType").or_insert_with(|| json!("application/octet-stream"));
    }
    if let Some(Value::String(path)) = item.get_mut("parentReference").and_then(|parent| parent.get_mut("path")) {
        let full = percent_decode_str(path).decode_utf8_lossy();
        // A library has its number in there, and `OpenDAL` only knows the own OneDrive. No name can have a colon.
        *path = full.find("/root:").map_or_else(|| full.to_string(), |at| format!("/drive{}", &full[at..]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::documents::GOOGLE;

    fn names(answer: &Value, list: &str) -> Vec<String> {
        let tidy: Value = serde_json::from_slice(&only_files(answer.to_string().as_bytes()).unwrap()).unwrap();
        let name = |item: &Value| item["name"].as_str().unwrap().to_owned();
        tidy[list].as_array().unwrap().iter().map(name).collect()
    }

    #[test]
    fn only_files_and_folders_stay_in_a_list() {
        let onedrive = json!({ "@odata.nextLink": "next", "value": [
            { "name": "Letter.txt", "file": {} }, { "name": "Photos", "folder": { "childCount": 1 } },
            { "name": "My notebook", "size": 9 },
        ]});
        assert_eq!(names(&onedrive, "value"), ["Letter.txt", "Photos"]);
        let google = json!({ "files": [
            { "name": "Letter.txt", "mimeType": "text/plain" },
            { "id": "1", "name": "Plan", "mimeType": format!("{GOOGLE}document") },
            { "name": "Photos", "mimeType": format!("{GOOGLE}folder") },
            { "name": "Shared", "mimeType": format!("{GOOGLE}shortcut") },
        ]});
        assert_eq!(names(&google, "files"), ["Letter.txt", "Plan.gdoc.html", "Photos"]);
        let dropbox = json!({ "entries": [
            { "name": "Letter.txt", "is_downloadable": true }, { "name": "Photos" },
            { "name": "Ideas.paper", "is_downloadable": false },
        ]});
        assert_eq!(names(&dropbox, "entries"), ["Letter.txt", "Photos"]);
    }

    #[test]
    fn a_file_can_have_any_name() {
        let about =
            |path: &str| concerns(&Url::parse(&format!("https://graph.microsoft.com/v1.0/me/drive/{path}")).unwrap());
        for path in ["root/children", "root:/Plans:/children", "root:/Plans/versions", "root:/Plans/content"] {
            assert!(about(path), "{path}");
        }
        for path in ["root:/Plans/Letter.txt:/content", "items/1/versions", "items/1/versions/2/content"] {
            assert!(!about(path), "{path}");
        }
        let library = |path: &str| concerns(&Url::parse(&format!("https://graph.microsoft.com/v1.0/{path}")).unwrap());
        assert!(library("drives/b!1/root:/Plans:/children"));
        assert!(!library("drives/b!1/root:/Plans/Letter.txt:/content") && !library("sites/1/drives"));
    }

    #[test]
    fn the_rest_of_an_answer_stays_as_it_is() {
        let list = json!({ "@odata.nextLink": "next", "value": [] });
        let tidy: Value = serde_json::from_slice(&only_files(list.to_string().as_bytes()).unwrap()).unwrap();
        assert_eq!(tidy, list);
        for other in ["{\"error\":{\"code\":\"itemNotFound\"}}", "[1]", "hello", ""] {
            assert_eq!(only_files(other.as_bytes()), None, "{other}");
        }
    }

    #[test]
    fn a_notebook_keeps_its_name() {
        let notebook =
            json!({ "name": "My notebook", "parentReference": { "path": "/drive/root:/Caf%C3%A9%20100%25" } });
        let tidy: Value = serde_json::from_slice(&only_files(notebook.to_string().as_bytes()).unwrap()).unwrap();
        assert!(tidy["file"]["mimeType"].is_string());
        assert_eq!(tidy["parentReference"]["path"], "/drive/root:/Café 100%");
        let inside = json!({ "file": {}, "parentReference": { "path": "/drives/b!1/root:/Plans" } });
        let tidy: Value = serde_json::from_slice(&only_files(inside.to_string().as_bytes()).unwrap()).unwrap();
        assert_eq!(tidy["parentReference"]["path"], "/drive/root:/Plans");
    }
}
