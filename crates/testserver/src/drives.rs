//! The files behind [`Accounts`](crate::Accounts): one letter with a history, as each of the three services shows it.

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, RawQuery, State},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, patch, post, put},
};
use serde_json::{Value, json};

use crate::{accounts::Book, lock, word};

/// The same letter is at the top and in here, where the names have everything that can go wrong in an address.
pub const FOLDER: &str = "Anna's Büro & Co";
pub const DEEP: &str = "Grüsse 100% #1.txt";
const TOP: &str = "Letter.txt";
/// What Dropbox takes at once.
const DROPBOX_LIMIT: usize = 150 << 20;
const DOCUMENT: &str = "application/vnd.google-apps.document";
/// The number of a library of SharePoint. It has the same files as the OneDrive.
const LIBRARY: &str = "b!plans-1_2";

type Shared = State<Arc<Mutex<Book>>>;

pub(crate) fn router() -> Router<Arc<Mutex<Book>>> {
    Router::new()
        .merge(onedrive("/v1.0/me/drive"))
        .merge(onedrive(&format!("/v1.0/drives/{LIBRARY}")))
        .route("/v1.0/sites/{*path}", get(sharepoint))
        .route("/2/files/list_folder", post(dropbox_list))
        .route("/2/files/list_folder/get_latest_cursor", post(dropbox_latest))
        .route("/2/files/list_folder/continue", post(dropbox_news))
        .route("/drive/v3/changes/startPageToken", get(google_latest))
        .route("/drive/v3/changes", get(google_news))
        .route("/2/files/get_metadata", post(dropbox_look))
        .route("/2/files/list_revisions", post(dropbox_versions))
        .route("/2/files/download", post(dropbox_read))
        .route("/2/files/upload", post(dropbox_save))
        .route("/2/files/upload_session/{step}", post(dropbox_big))
        .route("/drive/v3/files", get(google_list))
        .route("/drive/v3/files/letter", get(google_look))
        .route("/drive/v3/files/letter/revisions", get(google_versions))
        .route("/drive/v3/files/letter/revisions/{version}", get(google_version))
        .route("/upload/drive/v3/files/letter", patch(google_save).put(google_piece).delete(onedrive_cancel))
        .layer(DefaultBodyLimit::disable())
}

fn onedrive(top: &str) -> Router<Arc<Mutex<Book>>> {
    Router::new()
        .route(&format!("{top}/root"), get(onedrive_top))
        .route(&format!("{top}/root/children"), get(onedrive_list))
        .route(&format!("{top}/root/delta"), get(onedrive_news))
        .route(&format!("{top}/root:/{{*path}}"), get(onedrive_look).put(onedrive_save).post(onedrive_begin))
        .route(&format!("{top}/items/letter/versions"), get(onedrive_versions))
        .route(&format!("{top}/items/letter/versions/{{version}}/content"), get(onedrive_version))
}

/// The addresses that carry their permission in themselves.
pub(crate) fn open() -> Router<Arc<Mutex<Book>>> {
    Router::new()
        .route("/given/{version}", get(onedrive_given))
        .route("/2/files/list_folder/longpoll", post(dropbox_wait))
        .route("/session", put(onedrive_piece).delete(onedrive_cancel))
        .layer(DefaultBodyLimit::disable())
}

impl Book {
    /// The number of the version from now. They are counted from 1.
    fn now(&self) -> usize {
        self.letter.len()
    }

    fn content(&self, version: usize) -> Option<&String> {
        self.letter.get(version.checked_sub(1)?)
    }

    /// What has arrived of a big file.
    fn arrived(&mut self) -> Option<Vec<u8>> {
        let parts = self.parts.take();
        parts.filter(|_| !std::mem::take(&mut self.forgetful))
    }

    fn save(&mut self, content: &Bytes) {
        self.letter.push(String::from_utf8_lossy(content).into_owned());
    }
}

fn time(version: usize) -> String {
    format!("2026-12-31T12:{version:02}:00Z")
}

fn known(path: &str) -> bool {
    let path = path.trim_start_matches('/');
    path == TOP || path.strip_prefix(FOLDER).and_then(|rest| rest.strip_prefix('/')) == Some(DEEP)
}

fn nothing() -> Response {
    StatusCode::NOT_FOUND.into_response()
}

fn bad(why: &str) -> Response {
    (StatusCode::BAD_REQUEST, why.to_owned()).into_response()
}

fn onedrive_item(name: &str, kind: &str, about: &Value) -> Value {
    json!({
        "id": name, "name": name, "size": 5, "eTag": "\"1\"", "lastModifiedDateTime": time(1),
        "parentReference": { "path": "/drive/root:", "driveId": "d", "id": "0" }, kind: about,
    })
}

fn onedrive_letter(book: &Book) -> Value {
    let mut letter = onedrive_item(TOP, "file", &json!({ "mimeType": "text/plain" }));
    let now = book.now();
    letter["id"] = json!("letter");
    letter["size"] = json!(book.content(now).map(String::len));
    letter["eTag"] = json!(format!("\"{now}\""));
    letter["lastModifiedDateTime"] = json!(time(now));
    letter
}

async fn onedrive_top() -> Json<Value> {
    Json(onedrive_item("root", "folder", &json!({ "childCount": 1 })))
}

async fn onedrive_list(State(book): Shared, asked: Uri) -> Json<Value> {
    // Real ones have such things between the files.
    let notebook = onedrive_item("Notebook", "package", &json!({ "type": "oneNote" }));
    let mut letter = onedrive_letter(&lock(&book));
    if asked.path().contains(LIBRARY) {
        letter["parentReference"]["path"] = json!(format!("/drives/{LIBRARY}/root:"));
    }
    Json(json!({ "value": [notebook, letter] }))
}

/// One site with another one in it. The libraries do not all fit on one page.
async fn sharepoint(Path(path): Path<String>, RawQuery(query): RawQuery) -> Response {
    let top = "https://contoso.sharepoint.com/sites/Team";
    let library = |id: &str, place: &str| json!({ "id": id, "webUrl": format!("{top}/{place}") });
    Json(match (path.as_str(), query.as_deref()) {
        ("contoso.sharepoint.com:/sites/Team", _) => json!({ "id": "contoso.sharepoint.com,1,1" }),
        ("contoso.sharepoint.com:/sites/Team/Office", _) => json!({ "id": "contoso.sharepoint.com,1,2" }),
        ("contoso.sharepoint.com,1,1/drive" | "contoso.sharepoint.com,1,2/drive", _) => json!({ "id": LIBRARY }),
        ("contoso.sharepoint.com,1,1/drives", Some("$skiptoken=2")) => {
            json!({ "value": [library(LIBRARY, "Our%20plans")] })
        }
        ("contoso.sharepoint.com,1,1/drives", _) => json!({
            "value": [library("b!other", "Shared%20Documents"), library("b!other", "Our")],
            "@odata.nextLink": format!("https://graph.microsoft.com/v1.0/sites/{}?$skiptoken=2", path),
        }),
        ("contoso.sharepoint.com,1,2/drives", _) => json!({ "value": [library(LIBRARY, "Office/Keys")] }),
        (other, _) if other.starts_with("contoso.") => return nothing(),
        _ => return bad("Invalid hostname for this tenancy"),
    })
    .into_response()
}

/// At work, Microsoft writes something into every document of Office.
fn stored(content: &Bytes) -> Bytes {
    if content.starts_with(b"PK") { [content, &b" and where it belongs"[..]].concat().into() } else { content.clone() }
}

async fn onedrive_look(
    State(book): Shared,
    Path(path): Path<String>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
) -> Response {
    if path.strip_suffix(":/content").is_some_and(known) {
        let book = lock(&book);
        return book.content(book.now()).map_or_else(nothing, |text| part_of(text, &headers));
    }
    if !known(&path) {
        return nothing();
    }
    let letter = onedrive_letter(&lock(&book));
    match query.as_deref() {
        Some("$select=id") => Json(json!({ "id": letter["id"] })).into_response(),
        Some("$select=id,eTag") => Json(json!({ "id": letter["id"], "eTag": letter["eTag"] })).into_response(),
        _ => Json(letter).into_response(),
    }
}

async fn onedrive_save(
    State(book): Shared,
    Path(path): Path<String>,
    RawQuery(query): RawQuery,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if query.is_some_and(|query| query.contains("conflictBehavior=fail")) {
        return StatusCode::CONFLICT.into_response();
    }
    if !path.strip_suffix(":/content").is_some_and(known) {
        return nothing();
    }
    let mut book = lock(&book);
    let wanted = headers.get(header::IF_MATCH).and_then(|value| value.to_str().ok());
    if wanted.is_some_and(|mark| mark != format!("\"{}\"", book.now())) {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    book.save(&stored(&body));
    Json(onedrive_letter(&book)).into_response()
}

/// The version is only compared here, and not when the file is complete.
async fn onedrive_begin(
    State(book): Shared,
    Path(path): Path<String>,
    headers: HeaderMap,
    Json(question): Json<Value>,
) -> Response {
    if !path.strip_suffix(":/createUploadSession").is_some_and(known) {
        return nothing();
    }
    let mut book = lock(&book);
    let wanted = headers.get(header::IF_MATCH).and_then(|value| value.to_str().ok());
    if wanted.is_some_and(|mark| mark != format!("\"{}\"", book.now())) {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    if question["item"]["@microsoft.graph.conflictBehavior"] != "replace" {
        return StatusCode::CONFLICT.into_response();
    }
    book.parts = Some(Vec::new());
    Json(json!({ "uploadUrl": "https://somewhere.example/session", "expirationDateTime": time(59) })).into_response()
}

async fn onedrive_piece(State(book): Shared, headers: HeaderMap, body: Bytes) -> Response {
    if headers.contains_key(header::AUTHORIZATION) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let range = headers.get(header::CONTENT_RANGE).and_then(|range| range.to_str().ok()?.strip_prefix("bytes "));
    let Some((range, size)) = range.and_then(|range| range.split_once('/')) else { return bad("no range") };
    let mut book = lock(&book);
    if let Some(rival) = book.rival.take() {
        book.letter.push(rival);
    }
    let Some(mut parts) = book.arrived() else { return nothing() };
    if range != format!("{}-{}", parts.len(), parts.len() + body.len() - 1) {
        return StatusCode::RANGE_NOT_SATISFIABLE.into_response();
    }
    parts.extend_from_slice(&body);
    if size == parts.len().to_string() {
        book.save(&stored(&parts.into()));
        return Json(onedrive_letter(&book)).into_response();
    }
    if !body.len().is_multiple_of(320 << 10) || body.len() >= 60 << 20 {
        return bad("a piece has the wrong size");
    }
    book.parts = Some(parts);
    (StatusCode::ACCEPTED, Json(json!({ "nextExpectedRanges": [] }))).into_response()
}

async fn onedrive_cancel(State(book): Shared) -> StatusCode {
    lock(&book).parts = None;
    StatusCode::NO_CONTENT
}

async fn onedrive_versions(State(book): Shared) -> Json<Value> {
    let book = lock(&book);
    let about = |version: usize| {
        let size = book.content(version).map(String::len);
        json!({ "id": format!("{version}.0"), "size": size, "lastModifiedDateTime": time(version) })
    };
    Json(json!({ "value": (1..=book.now()).rev().map(about).collect::<Vec<_>>() }))
}

async fn onedrive_version(State(book): Shared, Path(version): Path<String>) -> Response {
    let book = lock(&book);
    match version.strip_suffix(".0").and_then(|version| version.parse::<usize>().ok()) {
        Some(version) if version == book.now() => bad("the content of the current version is somewhere else"),
        // Another name for the same server, as the real one sends people to another one.
        Some(version) => Redirect::to(&format!("http://localhost:{}/given/{version}", book.port)).into_response(),
        None => nothing(),
    }
}

async fn onedrive_given(State(book): Shared, Path(version): Path<usize>, headers: HeaderMap) -> Response {
    if headers.contains_key(header::AUTHORIZATION) {
        return bad("the key has no business here");
    }
    lock(&book).content(version).map_or_else(nothing, |content| content.clone().into_response())
}

fn dropbox_letter(book: &Book, version: usize) -> Value {
    json!({
        ".tag": "file", "id": "id:letter", "name": TOP, "size": book.content(version).map(String::len),
        "path_display": "/Letter.txt", "path_lower": "/letter.txt", "rev": format!("{version:09x}"),
        // The other time is the one of the file, and may be years ago.
        "client_modified": "2020-02-29T12:00:00Z", "server_modified": time(version),
    })
}

/// The question is in a header if the body is for the content of a file.
fn dropbox_question(headers: &HeaderMap) -> Option<Value> {
    serde_json::from_str(headers.get("dropbox-api-arg")?.to_str().ok()?).ok()
}

fn dropbox_problem(why: &str) -> Response {
    (StatusCode::CONFLICT, json!({ "error_summary": why, "error": { ".tag": "path" } }).to_string()).into_response()
}

fn dropbox_absent() -> Response {
    dropbox_problem("path/not_found/..")
}

fn asked_for(question: &Value) -> bool {
    question["path"].as_str().is_some_and(known)
}

async fn dropbox_list(State(book): Shared) -> Json<Value> {
    let book = lock(&book);
    let letter = dropbox_letter(&book, book.now());
    let mut paper = letter.clone();
    for (name, value) in [("name", json!("Ideas.paper")), ("id", json!("id:2")), ("is_downloadable", json!(false))] {
        paper[name] = value;
    }
    Json(json!({ "entries": [paper, letter], "cursor": "", "has_more": false }))
}

/// The place in the list of what has happened is the number of versions.
fn place(text: &str) -> Option<usize> {
    text.strip_prefix("place-")?.parse().ok()
}

async fn dropbox_latest(State(book): Shared, Json(question): Json<Value>) -> Response {
    // The top is an empty text for Dropbox.
    if question["recursive"] != true || question["path"] == "/" {
        return bad("this is not a question for everything");
    }
    Json(json!({ "cursor": format!("place-{}", lock(&book).now()) })).into_response()
}

async fn dropbox_wait(State(book): Shared, headers: HeaderMap, Json(question): Json<Value>) -> Response {
    let Some(place) = question["cursor"].as_str().and_then(place) else { return bad("no cursor") };
    if headers.contains_key(header::AUTHORIZATION) || question["timeout"].as_u64().is_none_or(|time| time < 30) {
        return bad("no key, and at least half a minute");
    }
    while lock(&book).now() == place {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    Json(json!({ "changes": true })).into_response()
}

async fn dropbox_news(State(book): Shared, Json(question): Json<Value>) -> Response {
    let Some(place) = question["cursor"].as_str().and_then(place) else { return bad("no cursor") };
    let book = lock(&book);
    // One after the other, to see whether somebody asks for the rest.
    let next = (place + 1).min(book.now());
    let mut deep = dropbox_letter(&book, next);
    deep["path_display"] = json!(format!("/{FOLDER}/{DEEP}"));
    let entries = if next == place { Vec::new() } else { vec![dropbox_letter(&book, next), deep] };
    Json(json!({ "entries": entries, "cursor": format!("place-{next}"), "has_more": next < book.now() }))
        .into_response()
}

async fn dropbox_look(State(book): Shared, Json(question): Json<Value>) -> Response {
    if !asked_for(&question) {
        return dropbox_absent();
    }
    let book = lock(&book);
    Json(dropbox_letter(&book, book.now())).into_response()
}

async fn dropbox_versions(State(book): Shared, Json(question): Json<Value>) -> Response {
    if !asked_for(&question) {
        return dropbox_absent();
    }
    let book = lock(&book);
    let entries: Vec<_> = (1..=book.now()).rev().map(|version| dropbox_letter(&book, version)).collect();
    Json(json!({ "is_deleted": false, "entries": entries, "has_more": false })).into_response()
}

/// A whole file, a part of it, or an earlier version.
async fn dropbox_read(State(book): Shared, headers: HeaderMap) -> Response {
    let Some(question) = dropbox_question(&headers) else { return bad("could not decode input as JSON") };
    let path = question["path"].as_str().unwrap_or_default();
    let book = lock(&book);
    let version = match path.strip_prefix("rev:") {
        Some(version) if version.len() >= 9 => usize::from_str_radix(version, 16).ok(),
        _ => known(path).then(|| book.now()),
    };
    version.and_then(|version| book.content(version)).map_or_else(dropbox_absent, |text| part_of(text, &headers))
}

fn part_of(text: &str, headers: &HeaderMap) -> Response {
    let range =
        headers.get(header::RANGE).and_then(|range| range.to_str().ok()?.strip_prefix("bytes=")?.split_once('-'));
    let range = range.and_then(|(from, to)| Some((from.parse::<usize>().ok()?, to.parse::<usize>().ok()?)));
    match range {
        None => text.to_owned().into_response(),
        Some((from, _)) if from >= text.len() => StatusCode::RANGE_NOT_SATISFIABLE.into_response(),
        Some((from, to)) => {
            let part = text.as_bytes()[from..text.len().min(to + 1)].to_vec();
            (StatusCode::PARTIAL_CONTENT, part).into_response()
        }
    }
}

fn dropbox_commit(book: &mut Book, commit: &Value, content: &Bytes) -> Response {
    if !commit["path"].as_str().is_some_and(known) {
        return dropbox_problem("path/disallowed_name/..");
    }
    if let Some(rival) = book.rival.take() {
        book.letter.push(rival);
    }
    // The letter is always there, so `add` never fits.
    if commit["mode"]["update"] != json!(format!("{:09x}", book.now())) || commit["strict_conflict"] != json!(true) {
        return dropbox_problem("path/conflict/file/..");
    }
    book.save(content);
    Json(dropbox_letter(book, book.now())).into_response()
}

async fn dropbox_save(State(book): Shared, headers: HeaderMap, body: Bytes) -> Response {
    let Some(commit) = dropbox_question(&headers) else { return bad("could not decode input as JSON") };
    if body.len() > DROPBOX_LIMIT {
        return dropbox_problem("payload_too_large/..");
    }
    dropbox_commit(&mut lock(&book), &commit, &body)
}

async fn dropbox_big(State(book): Shared, Path(step): Path<String>, headers: HeaderMap, body: Bytes) -> Response {
    let Some(question) = dropbox_question(&headers) else { return bad("could not decode input as JSON") };
    if body.len() > DROPBOX_LIMIT {
        return dropbox_problem("payload_too_large/..");
    }
    let mut book = lock(&book);
    if step == "start" {
        book.parts = Some(body.to_vec());
        return Json(json!({ "session_id": "session" })).into_response();
    }
    let cursor = &question["cursor"];
    let top = if step == "finish" { "lookup_failed/" } else { "" };
    let Some(mut parts) = book.arrived().filter(|_| cursor["session_id"] == "session") else {
        return dropbox_problem(&format!("{top}not_found/.."));
    };
    if cursor["offset"] != json!(parts.len()) {
        return dropbox_problem(&format!("{top}incorrect_offset/.."));
    }
    parts.extend_from_slice(&body);
    if step == "append_v2" {
        book.parts = Some(parts);
        return Json(Value::Null).into_response();
    }
    dropbox_commit(&mut book, &question["commit"], &parts.into())
}

fn google_letter(book: &Book) -> Value {
    let now = book.now();
    json!({
        "id": "letter", "name": TOP, "size": book.content(now).map(|text| text.len().to_string()),
        "mimeType": "text/plain", "modifiedTime": time(now), "parents": ["root"], "headRevisionId": format!("r{now}"),
    })
}

async fn google_list(State(book): Shared, RawQuery(query): RawQuery) -> Json<Value> {
    let question = word(&query.unwrap_or_default(), "q");
    let letter = google_letter(&lock(&book));
    if !question.starts_with("name = ") {
        let document = json!({
            "id": "2", "name": "Ideas", "mimeType": DOCUMENT, "modifiedTime": time(1), "parents": ["root"],
        });
        return Json(json!({ "files": [document, letter] }));
    }
    let folder = json!({ "id": "folder", "name": FOLDER, "mimeType": "application/vnd.google-apps.folder" });
    let all = [("root", TOP, &letter), ("root", FOLDER, &folder), ("folder", DEEP, &letter)];
    let found = all.iter().find(|(parent, name, _)| {
        let name = name.replace('\'', r"\'");
        question.starts_with(&format!("name = '{name}' and '{parent}' in parents and trashed = false"))
    });
    Json(json!({ "files": found.map(|(_, _, item)| item).into_iter().collect::<Vec<_>>() }))
}

async fn google_latest(State(book): Shared) -> Json<Value> {
    Json(json!({ "startPageToken": format!("place-{}", lock(&book).now()) }))
}

async fn google_news(State(book): Shared, RawQuery(query): RawQuery) -> Response {
    let query = query.unwrap_or_default();
    let place = query.split('&').find_map(|part| place(part.strip_prefix("pageToken=")?));
    let Some(place) = place else { return bad("no page") };
    let now = lock(&book).now();
    if place == now {
        return Json(json!({ "changes": [], "newStartPageToken": format!("place-{now}") })).into_response();
    }
    Json(json!({ "changes": [{ "fileId": "letter" }], "nextPageToken": format!("place-{}", place + 1) }))
        .into_response()
}

async fn onedrive_news(State(book): Shared, RawQuery(query): RawQuery) -> Response {
    let query = query.unwrap_or_default();
    let (now, token) = (lock(&book).now(), query.split('&').find_map(|part| part.strip_prefix("token=")));
    let place = match token {
        Some("latest") => now,
        Some(text) => match place(text) {
            Some(place) => place,
            None => return StatusCode::GONE.into_response(),
        },
        None => return bad("everything would be too much"),
    };
    let link = |place| format!("https://graph.microsoft.com/v1.0/me/drive/root/delta?token=place-{place}");
    if place == now {
        return Json(json!({ "value": [], "@odata.deltaLink": link(now) })).into_response();
    }
    Json(json!({ "value": [{ "id": "letter" }], "@odata.nextLink": link(place + 1) })).into_response()
}

async fn google_look(State(book): Shared) -> Json<Value> {
    Json(google_letter(&lock(&book)))
}

/// The oldest first, and never all at once.
async fn google_versions(State(book): Shared, RawQuery(query): RawQuery) -> Json<Value> {
    let book = lock(&book);
    let first = word(&query.unwrap_or_default(), "pageToken").parse().unwrap_or(1);
    let size = book.content(first).map(|text| text.len().to_string());
    let mut answer = json!({ "revisions": [{ "id": format!("r{first}"), "size": size, "modifiedTime": time(first) }] });
    if first < book.now() {
        answer["nextPageToken"] = json!((first + 1).to_string());
    }
    Json(answer)
}

async fn google_version(State(book): Shared, Path(version): Path<String>, RawQuery(query): RawQuery) -> Response {
    if query.as_deref() != Some("alt=media") {
        return bad("only the content is here");
    }
    let version = version.strip_prefix('r').and_then(|version| version.parse().ok());
    let book = lock(&book);
    version.and_then(|version| book.content(version)).map_or_else(nothing, |text| text.clone().into_response())
}

/// Never compares a version, and does not always take everything that it gets.
async fn google_piece(State(book): Shared, headers: HeaderMap, body: Bytes) -> Response {
    const STEP: usize = 256 << 10;
    let range = headers.get(header::CONTENT_RANGE).and_then(|range| range.to_str().ok()?.strip_prefix("bytes "));
    let Some((range, size)) = range.and_then(|range| range.split_once('/')) else { return bad("no range") };
    let mut book = lock(&book);
    if let Some(rival) = book.rival.take() {
        book.letter.push(rival);
    }
    let Some(mut parts) = book.arrived() else { return StatusCode::GONE.into_response() };
    if range != format!("{}-{}", parts.len(), parts.len() + body.len() - 1) {
        return bad("this piece does not fit");
    }
    if size == (parts.len() + body.len()).to_string() {
        parts.extend_from_slice(&body);
        book.save(&parts.into());
        return Json(google_letter(&book)).into_response();
    }
    if !body.len().is_multiple_of(STEP) {
        return bad("a piece has the wrong size");
    }
    let taken = if parts.is_empty() && body.len() > STEP { body.len() - STEP } else { body.len() };
    parts.extend_from_slice(&body[..taken]);
    let range = format!("bytes=0-{}", parts.len() - 1);
    book.parts = Some(parts);
    (StatusCode::PERMANENT_REDIRECT, [(header::RANGE, range)]).into_response()
}

async fn google_save(State(book): Shared, RawQuery(query): RawQuery, body: Bytes) -> Response {
    let mut book = lock(&book);
    if word(&query.unwrap_or_default(), "uploadType") == "resumable" {
        book.parts = Some(Vec::new());
        let session = "https://www.googleapis.com/upload/drive/v3/files/letter?uploadType=resumable&upload_id=1";
        return [(header::LOCATION, session)].into_response();
    }
    book.save(&body);
    Json(google_letter(&book)).into_response()
}
