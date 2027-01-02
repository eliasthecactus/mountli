//! Letters, tables and slides of Google. They only exist on its website, and nobody can read them as a file.
//!
//! So each of them becomes a small page that leads there. A browser opens it, on every system. This happens between
//! OpenDAL and Google: questions and answers are changed on their way, and everything else sees an ordinary file.

use futures_util::stream;
use http::{HeaderMap, Response, StatusCode, header};
use opendal::{Buffer, HttpBody};
use reqwest::Url;
use serde_json::{Map, Value, json};

/// How Google calls everything that is no file.
pub const GOOGLE: &str = "application/vnd.google-apps.";
const FILES: &str = "/drive/v3/files";
/// Our own word in an answer of Google, with the kind of the document.
const DOCUMENT: &str = "document";

/// How Google calls it, what its name ends with here, and where it is on the website.
type Kind = (&'static str, &'static str, &'static str);

const KINDS: [Kind; 5] = [
    ("document", ".gdoc.html", "document"),
    ("spreadsheet", ".gsheet.html", "spreadsheets"),
    ("presentation", ".gslides.html", "presentation"),
    ("drawing", ".gdraw.html", "drawings"),
    ("form", ".gform.html", "forms"),
];

fn by_ending(name: &str) -> Option<(&'static Kind, &str)> {
    let found = KINDS.iter().find_map(|kind| Some((kind, name.strip_suffix(kind.1)?)));
    found.filter(|(_, stem)| !stem.is_empty())
}

/// What a name must keep at its end, if it could be one of these documents.
pub fn ending(name: &str) -> Option<&'static str> {
    by_ending(name).map(|(kind, _)| kind.1)
}

/// Whether this answer of Google is about such a document.
pub fn is_one(about: &Value) -> bool {
    about[DOCUMENT].is_string()
}

/// The name that Google knows.
pub fn at_google(name: &str) -> &str {
    by_ending(name).map_or(name, |(_, stem)| stem)
}

fn page(kind: &Kind, id: &str) -> String {
    let place = format!("https://docs.google.com/{}/d/{id}/edit", kind.2);
    format!(
        "<!doctype html>\n<meta charset=\"utf-8\">\n<meta http-equiv=\"refresh\" content=\"0; url={place}\">\n\
         <p><a href=\"{place}\">{place}</a></p>\n"
    )
}

/// Makes a file out of a document in an answer. Says whether anybody can do something with the item.
pub fn show(item: &mut Map<String, Value>) -> bool {
    let text = |name: &str| item.get(name).and_then(Value::as_str);
    let Some(kind) = text("mimeType").and_then(|kind| kind.strip_prefix(GOOGLE)) else { return true };
    if kind == "folder" {
        return true;
    }
    let Some(kind) = KINDS.iter().find(|known| known.0 == kind) else { return false };
    // It becomes a part of a page, so nothing else may be in it.
    let good = |id: &&str| id.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_".contains(&byte));
    let Some(id) = text("id").filter(good) else { return false };
    let (size, name) = (page(kind, id).len().to_string(), text("name").map(|name| format!("{name}{}", kind.1)));
    item.insert("size".to_owned(), json!(size));
    item.insert("mimeType".to_owned(), json!("text/html"));
    item.insert(DOCUMENT.to_owned(), json!(kind.0));
    if let Some(name) = name {
        item.insert("name".to_owned(), json!(name));
    }
    true
}

/// Whether this asks for everything that is known about one item.
pub fn about_one(url: &Url) -> bool {
    one(url).is_some() && !wants_content(url)
}

fn one(url: &Url) -> Option<&str> {
    url.path().strip_prefix(FILES)?.strip_prefix('/').filter(|id| !id.contains('/'))
}

fn wants_content(url: &Url) -> bool {
    url.query_pairs().any(|(name, value)| name == "alt" && value == "media")
}

/// A question for a name also finds the document that is shown under it.
pub fn question(mut url: Url) -> Url {
    if url.path() != FILES {
        return url;
    }
    let pairs: Vec<_> = url.query_pairs().into_owned().collect();
    let changed = pairs.iter().find(|(name, _)| name == "q").and_then(|(_, question)| {
        let rest = question.strip_prefix("name = '")?;
        let end = rest.char_indices().scan(false, |escaped, (at, sign)| {
            let ends = sign == '\'' && !*escaped;
            *escaped = sign == '\\' && !*escaped;
            Some(ends.then_some(at))
        });
        let (name, rest) = rest.split_at(end.flatten().next()?);
        let ((kind, ..), stem) = by_ending(name)?;
        let rest = &rest[1..];
        Some(format!("(name = '{name}' or (name = '{stem}' and mimeType = '{GOOGLE}{kind}')){rest}"))
    });
    if let Some(changed) = changed {
        let pairs = pairs.iter().map(|(name, value)| (name, if name == "q" { &changed } else { value }));
        url.query_pairs_mut().clear().extend_pairs(pairs);
    }
    url
}

/// A new name or another folder for one item. `OpenDAL` names the folders in the content of the question, and Google
/// only takes them from the address.
pub fn change(url: &mut Url, body: &[u8], document: bool) -> Option<Vec<u8>> {
    one(url)?;
    let mut change: Map<String, Value> = serde_json::from_slice(body).ok()?;
    for name in ["addParents", "removeParents"] {
        if let Some(Value::Array(folders)) = change.remove(name) {
            let folders: Vec<_> = folders.iter().filter_map(Value::as_str).collect();
            url.query_pairs_mut().append_pair(name, &folders.join(","));
        }
    }
    if document && let Some(Value::String(name)) = change.get_mut("name") {
        *name = at_google(name).to_owned();
    }
    serde_json::to_vec(&change).ok()
}

/// What to ask Google after it has refused the content of an item: whether it is such a document.
pub fn doubt(url: &Url) -> Option<Url> {
    let mut url = url.clone();
    one(&url).filter(|_| wants_content(&url))?;
    url.query_pairs_mut().clear().append_pair("fields", "id,mimeType").append_pair("supportsAllDrives", "true");
    Some(url)
}

/// The page, in place of the content that Google does not give.
pub fn content(about: &Value, asked: &HeaderMap) -> Option<Response<HttpBody>> {
    let kind = KINDS.iter().find(|kind| about[DOCUMENT] == kind.0)?;
    let page = page(kind, about["id"].as_str()?).into_bytes();
    let all = page.len();
    let range = asked.get(header::RANGE).and_then(|range| range.to_str().ok()?.strip_prefix("bytes=")?.split_once('-'));
    let answer = Response::builder();
    let (answer, page) = match range {
        None => (answer.status(StatusCode::OK), page),
        Some((from, to)) => {
            let from: usize = from.parse().ok()?;
            let to = to.parse().map_or(all, |to: usize| (to + 1).min(all));
            if from >= to {
                let nothing = HttpBody::new(stream::empty(), Some(0));
                return answer.status(StatusCode::RANGE_NOT_SATISFIABLE).body(nothing).ok();
            }
            let about = format!("bytes {from}-{}/{all}", to - 1);
            (answer.status(StatusCode::PARTIAL_CONTENT).header(header::CONTENT_RANGE, about), page[from..to].to_vec())
        }
    };
    let length = page.len() as u64;
    let pieces = stream::iter([Ok(Buffer::from(page))]);
    answer.header(header::CONTENT_LENGTH, length).body(HttpBody::new(pieces, Some(length))).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(question: &str) -> String {
        let pairs = [("q", question), ("pageSize", "1")];
        let url = Url::parse_with_params("https://www.googleapis.com/drive/v3/files", pairs).unwrap();
        let url = super::question(url);
        assert_eq!(url.query_pairs().nth(1).unwrap().1, "1");
        url.query_pairs().next().unwrap().1.into_owned()
    }

    #[test]
    fn a_question_for_a_page_finds_the_document() {
        for same in ["name = 'Plan.txt' and 'root' in parents", "'root' in parents", "name = '.gdoc.html' and 'a' in b"]
        {
            assert_eq!(asked(same), same);
        }
        assert_eq!(
            asked(r"name = 'Anna\'s \\.gsheet.html' and 'root' in parents and trashed = false"),
            r"(name = 'Anna\'s \\.gsheet.html' or (name = 'Anna\'s \\' and mimeType = 'application/vnd.google-apps.spreadsheet')) and 'root' in parents and trashed = false"
        );
    }

    #[test]
    fn a_document_becomes_a_page_that_leads_to_it() {
        let item = |kind: &str, id: &str| {
            let item = json!({ "id": id, "name": "Plan", "mimeType": format!("{GOOGLE}{kind}") });
            let Value::Object(mut item) = item else { unreachable!() };
            let good = show(&mut item);
            (good, Value::Object(item))
        };
        let (good, letter) = item("document", "a-b_1");
        assert!(good && is_one(&letter));
        assert_eq!((&letter["name"], &letter["mimeType"]), (&json!("Plan.gdoc.html"), &json!("text/html")));
        let whole = content(&letter, &HeaderMap::new()).unwrap();
        assert_eq!(whole.headers()[header::CONTENT_LENGTH], letter["size"].as_str().unwrap());
        assert_eq!(
            item("folder", "1"),
            (true, json!({ "id": "1", "name": "Plan", "mimeType": format!("{GOOGLE}folder") }))
        );
        for (kind, id) in [("shortcut", "1"), ("document", "\"><script>")] {
            assert!(!item(kind, id).0, "{kind} {id}");
        }
        let mut part = HeaderMap::new();
        part.insert(header::RANGE, "bytes=2-8".parse().unwrap());
        let answer = content(&letter, &part).unwrap();
        assert_eq!(
            (answer.status(), &answer.headers()[header::CONTENT_LENGTH]),
            (StatusCode::PARTIAL_CONTENT, &"7".parse().unwrap())
        );
        part.insert(header::RANGE, "bytes=900-".parse().unwrap());
        assert_eq!(content(&letter, &part).unwrap().status(), StatusCode::RANGE_NOT_SATISFIABLE);
    }

    #[test]
    fn google_finds_the_folders_in_the_address() {
        let mut url = Url::parse("https://www.googleapis.com/drive/v3/files/1?fields=id").unwrap();
        let body = json!({ "name": "New.gdoc.html", "addParents": ["a"], "removeParents": ["b"] }).to_string();
        let sent = change(&mut url, body.as_bytes(), true).unwrap();
        assert_eq!(sent, br#"{"name":"New"}"#);
        assert_eq!(url.query(), Some("fields=id&addParents=a&removeParents=b"));
        assert_eq!(change(&mut url, body.as_bytes(), false).unwrap(), br#"{"name":"New.gdoc.html"}"#);
        let mut other = Url::parse("https://www.googleapis.com/drive/v3/files/1/copy").unwrap();
        assert_eq!(change(&mut other, body.as_bytes(), false), None);
    }
}
