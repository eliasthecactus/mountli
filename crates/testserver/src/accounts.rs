//! A service such as Dropbox, Google Drive or OneDrive, imitated: the page for the login, the keys that come out of
//! it, and one file with a history.
//!
//! It is stricter than the real ones. A lasting key works exactly once and is replaced each time.

use std::{
    collections::{BTreeMap, HashMap},
    io,
    net::SocketAddr,
    sync::{Arc, Mutex},
};

use axum::{
    Router,
    extract::{Request, State},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
};
use base64::{Engine, prelude::BASE64_URL_SAFE_NO_PAD};
use percent_encoding::{NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::json;
use sha2::{Digest, Sha256};

use crate::{
    drives, invented, lock, run,
    things::{Question, Things},
    word,
};

#[derive(Default)]
pub(crate) struct Book {
    /// For each code: the checksum and the address that the page was called with.
    codes: HashMap<String, (String, String)>,
    /// The only one that works.
    lasting: String,
    key: String,
    secret: Option<String>,
    asked: Vec<String>,
    /// Every version of the only file, the oldest first.
    pub(crate) letter: Vec<String>,
    pub(crate) elsewhere: u16,
    /// What somebody else saves while the next upload is on its way.
    pub(crate) rival: Option<String>,
    /// A big file that is not complete yet.
    pub(crate) parts: Option<Vec<u8>>,
    pub(crate) forgetful: bool,
    /// Once there is something in here, the letter is gone.
    pub(crate) things: Things,
    /// The next answer to this path, whatever the question is.
    instead: Option<(String, u16, String)>,
}

pub struct Accounts {
    book: Arc<Mutex<Book>>,
    address: SocketAddr,
}

impl Accounts {
    pub fn start() -> io::Result<Self> {
        let letter = vec!["The very first letter".to_owned(), "Hello".to_owned()];
        let book = Arc::new(Mutex::new(Book { letter, ..Book::default() }));
        // The files of a test can have any number, so their addresses are in no list.
        let files = drives::router().fallback(|| async { StatusCode::NOT_FOUND });
        let files = files.layer(middleware::from_fn_with_state(book.clone(), with_key));
        let router = Router::new().route("/keys", post(keys)).merge(files).merge(drives::open());
        let address = run(([127, 0, 0, 1], 0).into(), router.with_state(book.clone()))?;
        // The real services send people to other addresses for some files. This one knows no key.
        let elsewhere = run(([127, 0, 0, 1], 0).into(), drives::open().with_state(book.clone()))?;
        lock(&book).elsewhere = elsewhere.port();
        Ok(Self { book, address })
    }

    pub fn address(&self) -> String {
        format!("http://{}", self.address)
    }

    /// Somebody has signed in some time ago. Answers with the lasting key.
    pub fn sign_in(&self) -> String {
        let mut book = lock(&self.book);
        book.lasting = invented();
        book.lasting.clone()
    }

    /// Files and folders in place of the letter, at Dropbox and Google Drive. Answers with the number of the last one.
    pub fn put(&self, path: &str, text: Option<&str>) -> String {
        lock(&self.book).things.put(path, text)
    }

    /// A document on the website of Google, such as a `spreadsheet`. Nobody can read it as a file.
    pub fn put_document(&self, path: &str, kind: &str) -> String {
        lock(&self.book).things.put_document(path, kind)
    }

    /// Somebody else deletes this.
    pub fn throw_away(&self, path: &str) -> String {
        lock(&self.book).things.throw_away(path)
    }

    /// This belongs to somebody else, or only the folder around it does.
    pub fn give_away(&self, id: &str, folder: bool) {
        lock(&self.book).things.give_away(id, folder);
    }

    /// Everything that is not in the trash. Files with their text.
    pub fn there(&self) -> BTreeMap<String, Option<String>> {
        lock(&self.book).things.there()
    }

    /// How many files and folders there are, with those in the trash.
    pub fn count(&self) -> usize {
        lock(&self.book).things.count()
    }

    /// The next answer to this path is another one.
    pub fn answer_once(&self, path: &str, status: u16, answer: &str) {
        lock(&self.book).instead = Some((path.to_owned(), status, answer.to_owned()));
    }

    /// Every version of the file, the oldest first.
    pub fn letter(&self) -> Vec<String> {
        lock(&self.book).letter.clone()
    }

    /// Somebody else saves this, while the next upload to Dropbox, or of a big file to OneDrive, is on its way.
    pub fn be_faster(&self, text: &str) {
        lock(&self.book).rival = Some(text.to_owned());
    }

    /// The service forgets the next big file while it is on its way.
    pub fn forget_upload(&self) {
        lock(&self.book).forgetful = true;
    }

    /// Whether pieces of a big file are still waiting for the rest.
    pub fn unfinished(&self) -> bool {
        lock(&self.book).parts.is_some()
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

async fn with_key(State(book): Shared, request: Request, next: Next) -> Response {
    let path = request.uri().path().to_owned();
    let given = request.headers().get(header::AUTHORIZATION);
    let given = given.and_then(|value| value.to_str().ok()?.strip_prefix("Bearer ")).unwrap_or_default();
    let good = !given.is_empty() && given == lock(&book).key;
    let instead = lock(&book).instead.take_if(|(wanted, ..)| *wanted == path);
    let answer = match instead {
        Some((_, status, answer)) => (StatusCode::from_u16(status).unwrap_or_default(), answer).into_response(),
        None if good && !lock(&book).things.is_empty() => {
            let question = Question::new(request).await;
            lock(&book).things.answer(&question)
        }
        None if good => next.run(request).await,
        None => StatusCode::UNAUTHORIZED.into_response(),
    };
    lock(&book).asked.push(format!("{path} {}", answer.status().as_u16()));
    answer
}
