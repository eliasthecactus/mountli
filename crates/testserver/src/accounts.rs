//! A service such as Dropbox, Google Drive or OneDrive, imitated: the page for the login, the keys that come out of
//! it, and just enough of the files to see whether a key works.
//!
//! It is stricter than the real ones. A lasting key works exactly once and is replaced each time.

use std::{
    collections::HashMap,
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, StatusCode, Uri, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{invented, lock, run, word};

#[derive(Default)]
struct Book {
    /// For each code: the checksum and the address that the page was called with.
    codes: HashMap<String, (String, String)>,
    /// The only one that works.
    lasting: String,
    key: String,
    secret: Option<String>,
    asked: Vec<String>,
}

pub struct Accounts {
    book: Arc<Mutex<Book>>,
    address: SocketAddr,
}

impl Accounts {
    pub fn start() -> io::Result<Self> {
        let book = Arc::<Mutex<Book>>::default();
        let router = Router::new()
            .route("/keys", post(keys))
            .route("/v1.0/me/drive/root", get(onedrive))
            .route("/v1.0/me/drive/root/children", get(onedrive))
            .route("/2/files/list_folder", post(dropbox))
            .route("/drive/v3/files", get(google))
            .with_state(book.clone());
        Ok(Self { book, address: run(([127, 0, 0, 1], 0).into(), router)? })
    }

    pub fn address(&self) -> String {
        format!("http://{}", self.address)
    }

    /// The program has to bring this secret as well.
    pub fn want_secret(&self, secret: &str) {
        lock(&self.book).secret = Some(secret.to_owned());
    }

    /// What a person does on the page with this address. Answers with where the browser goes then.
    pub fn visit(&self, page: &str, agree: bool) -> String {
        let query = page.split_once('?').map_or("", |(_, query)| query);
        let back = word(query, "redirect_uri");
        // As every browser writes it.
        let to = if back.ends_with('/') { back.clone() } else { format!("{back}/") };
        let state = utf8_percent_encode(&word(query, "state"), NON_ALPHANUMERIC).to_string();
        for (name, expected) in [("response_type", "code"), ("code_challenge_method", "S256")] {
            assert_eq!(word(query, name), expected, "{name}");
        }
        if !agree {
            return format!("{to}?error=access_denied&error_description=No&state={state}");
        }
        let code = invented();
        lock(&self.book).codes.insert(code.clone(), (word(query, "code_challenge"), back));
        format!("{to}?code={code}&state={state}")
    }

    /// The key that works right now is taken back before its time.
    pub fn end_key(&self) {
        lock(&self.book).key.clear();
    }

    /// Somebody removed Mountli from their account.
    pub fn end_login(&self) {
        let mut book = lock(&self.book);
        book.lasting.clear();
        book.key.clear();
    }

    /// What was asked for, such as `authorization_code`, or `/v1.0/me/drive/root/children 401`.
    pub fn asked(&self) -> Vec<String> {
        lock(&self.book).asked.clone()
    }

    pub fn lasting(&self) -> String {
        lock(&self.book).lasting.clone()
    }
}

type Shared = State<Arc<Mutex<Book>>>;

async fn keys(State(book): Shared, body: String) -> Response {
    let mut book = lock(&book);
    let kind = word(&body, "grant_type");
    book.asked.push(kind.clone());
    let no = |why: &str| (StatusCode::BAD_REQUEST, json!({ "error": why }).to_string()).into_response();
    // A program without a secret must not even mention one.
    let secret = body.split('&').any(|pair| pair.starts_with("client_secret=")).then(|| word(&body, "client_secret"));
    if word(&body, "client_id") != "mountli" || secret != book.secret {
        return no("invalid_client");
    }
    let good = match kind.as_str() {
        "authorization_code" => {
            let checksum = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(word(&body, "code_verifier")));
            book.codes.remove(&word(&body, "code")) == Some((checksum, word(&body, "redirect_uri")))
        }
        "refresh_token" => !book.lasting.is_empty() && word(&body, "refresh_token") == book.lasting,
        _ => false,
    };
    if !good {
        return no("invalid_grant");
    }
    (book.lasting, book.key) = (invented(), invented());
    let keys = json!({
        "token_type": "Bearer", "expires_in": 3600, "access_token": book.key, "refresh_token": book.lasting,
    });
    keys.to_string().into_response()
}

fn open(book: &Mutex<Book>, uri: &Uri, headers: &HeaderMap, answer: &Value) -> Response {
    let mut book = lock(book);
    let given = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()?.strip_prefix("Bearer "));
    let good = !book.key.is_empty() && given == Some(&book.key);
    let status = if good { StatusCode::OK } else { StatusCode::UNAUTHORIZED };
    book.asked.push(format!("{} {}", uri.path(), status.as_u16()));
    if good { answer.to_string().into_response() } else { status.into_response() }
}

async fn onedrive(State(book): Shared, request: Request) -> Response {
    let item = |name: &str, kind: &str, about: Value| {
        json!({
            "id": name, "name": name, "size": 5, "eTag": "\"1\"", "lastModifiedDateTime": "2026-12-31T12:00:00Z",
            "parentReference": { "path": "/drive/root:", "driveId": "d", "id": "0" }, kind: about,
        })
    };
    let answer = match request.uri().path().ends_with("/children") {
        // Real ones have such things between the files.
        true => json!({ "value": [
            item("Notebook", "package", json!({ "type": "oneNote" })),
            item("Letter.txt", "file", json!({ "mimeType": "text/plain" })),
        ] }),
        false => item("root", "folder", json!({ "childCount": 1 })),
    };
    open(&book, request.uri(), request.headers(), &answer)
}

async fn dropbox(State(book): Shared, request: Request) -> Response {
    let file = json!({
        ".tag": "file", "id": "1", "name": "Letter.txt", "size": 5, "path_display": "/Letter.txt",
        "path_lower": "/letter.txt", "client_modified": "2026-12-31T12:00:00Z", "rev": "1",
    });
    let paper = json!({ ".tag": "file", "id": "2", "name": "Ideas.paper", "size": 5, "path_display": "/Ideas.paper",
        "path_lower": "/ideas.paper", "client_modified": "2026-12-31T12:00:00Z", "rev": "1", "is_downloadable": false });
    let answer = json!({ "entries": [paper, file], "cursor": "", "has_more": false });
    open(&book, request.uri(), request.headers(), &answer)
}

async fn google(State(book): Shared, request: Request) -> Response {
    let file = json!({
        "id": "1", "name": "Letter.txt", "size": "5", "mimeType": "text/plain",
        "modifiedTime": "2026-12-31T12:00:00Z", "parents": ["root"],
    });
    let document = json!({
        "id": "2", "name": "Ideas", "mimeType": "application/vnd.google-apps.document",
        "modifiedTime": "2026-12-31T12:00:00Z", "parents": ["root"],
    });
    open(&book, request.uri(), request.headers(), &json!({ "files": [document, file] }))
}
