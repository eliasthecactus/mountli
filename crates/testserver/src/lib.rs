//! A WebDAV server for tests. It invents its files, remembers which parts were asked for, and can fall silent, lose an
//! answer or break off in the middle of a transfer, which is what a real server never does on request.

pub mod accounts;
mod cloud;
pub mod content;
pub mod drives;
mod files;
mod things;

use std::{
    collections::{BTreeMap, HashMap, VecDeque},
    convert::Infallible,
    fmt::Write as _,
    io,
    net::SocketAddr,
    ops::Range,
    sync::{
        Arc, LazyLock, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use axum::{
    Router,
    body::Body,
    extract::{Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use bytes::Bytes;
use percent_encoding::{AsciiSet, CONTROLS, percent_decode_str, utf8_percent_encode};
use sha2::{Digest, Sha256};
use tokio::{net::TcpListener, sync::watch};

use files::{File, Files, Node};

const PIECE: u64 = 64 * 1024;
const PATH: &AsciiSet =
    &CONTROLS.add(b' ').add(b'"').add(b'#').add(b'%').add(b'<').add(b'>').add(b'?').add(b'`').add(b'&');

/// A password for one test. It is another one every time.
///
/// # Panics
/// If the system has no random numbers.
pub fn password() -> String {
    let mut bytes = [0; 12];
    getrandom::fill(&mut bytes).expect("random numbers");
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// The password of what other programs have encrypted for the tests. It is the same everywhere, and everybody may know it.
pub static KNOWN_PASSWORD: LazyLock<String> = LazyLock::new(|| {
    let file = concat!(env!("CARGO_MANIFEST_DIR"), "/known-password.txt");
    std::fs::read_to_string(file).expect("the file with the known password")
});

/// What goes wrong with the next request that changes something.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The change happens, but nobody hears about it.
    LostAnswer,
    /// A folder moves file by file, as on a storage without real folders. For half a second, the old one is still to be
    /// seen, but empty.
    SlowMove,
    /// The connection breaks when half of the file has arrived, and the server keeps that half.
    HalfAFile,
    /// The server says no, with this status.
    Refused(u16),
    /// A small server with a lot to do. It takes this long until the change happens.
    Busy(Duration),
    /// The server says that everything went well, but has done nothing. Only for what should come back from the trash.
    Nothing,
    /// Nothing unusual. To let some requests pass before the one that fails.
    None,
}

pub struct Control {
    files: Mutex<Files>,
    cloud: Mutex<cloud::Cloud>,
    silent: watch::Sender<bool>,
    faults: Mutex<VecDeque<Fault>>,
    asked: Mutex<Vec<(String, Range<u64>)>>,
    changed: Mutex<Vec<String>>,
    history: Mutex<Vec<String>>,
    sent: AtomicU64,
    listed: AtomicUsize,
    /// Who has locked a file, and the secret that belongs to it. Without it, the server knows no locks.
    locks: Mutex<Option<BTreeMap<String, (String, String)>>>,
    /// Whoever locks a file that is not there gets an empty one, as RFC 4918 wants it.
    makes_empty_files: AtomicBool,
    /// Nobody may look at these.
    closed: Mutex<Vec<(String, StatusCode)>>,
    /// These cannot move, as with Windows while somebody has a file in them open.
    fixed: Mutex<Vec<String>>,
    /// What is free and what is used, if the server says it.
    room: Mutex<Option<(u64, u64)>>,
    instead: Mutex<Option<String>>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Control {
    /// From now on, new versions get marks that are not good enough for a comparison by the server.
    pub fn only_weak_marks(&self) {
        lock(&self.files).weak = true;
    }

    /// From now on, the server says how much room there is, in bytes.
    pub fn limit(&self, free: u64, used: u64) {
        *lock(&self.room) = Some((free, used));
    }

    /// From now on, the server knows locks.
    pub fn know_locks(&self) {
        lock(&self.locks).get_or_insert_default();
    }

    /// The same, and a lock for a file that is not there creates an empty one. Apache and others do this.
    pub fn know_locks_and_make_empty_files(&self) {
        self.know_locks();
        self.makes_empty_files.store(true, Ordering::Relaxed);
    }

    /// Somebody else opens a file, and has it until `release`.
    pub fn take(&self, path: &str, who: &str) {
        let secret = format!("opaquelocktoken:{}", password());
        lock(&self.locks).get_or_insert_default().insert(path.to_owned(), (who.to_owned(), secret));
        lock(&self.files).touch(path);
    }

    pub fn release(&self, path: &str) {
        lock(&self.locks).get_or_insert_default().remove(path);
        lock(&self.files).touch(path);
    }

    /// Everything that is locked, and by whom.
    pub fn locked(&self) -> Vec<(String, String)> {
        let locks = lock(&self.locks);
        locks.iter().flatten().map(|(path, (who, _))| (path.clone(), who.clone())).collect()
    }

    /// Whether the request names a lock that this file does not have. Servers refuse that like a file that has changed.
    fn outdated(&self, path: &str, headers: &HeaderMap) -> bool {
        let proof = headers.get("if").and_then(|proof| proof.to_str().ok()).unwrap_or_default();
        proof.contains("opaquelocktoken:")
            && !lock(&self.locks).iter().flatten().any(|(file, (_, secret))| file == path && proof.contains(&**secret))
    }

    /// Whether the request proves that this file, and everything in this folder, may change.
    fn allowed(&self, path: &str, headers: &HeaderMap) -> bool {
        let proof = headers.get("if").and_then(|proof| proof.to_str().ok()).unwrap_or_default();
        let inside = format!("{path}/");
        let locks = lock(&self.locks);
        let mut those = locks.iter().flatten().filter(|(file, _)| *file == path || file.starts_with(&inside));
        those.all(|(_, (_, secret))| proof.contains(secret.as_str()))
    }

    /// Somebody else writes a file.
    pub fn write(&self, path: &str, content: impl Into<Bytes>) {
        lock(&self.files).put(path, content.into(), None);
    }

    /// The same within the same second. Many servers give both versions the same mark then.
    pub fn write_in_the_same_second(&self, path: &str, content: impl Into<Bytes>) {
        let mut files = lock(&self.files);
        let version = files.get(path).and_then(|file| Some(file.as_ref()?.version));
        files.put(path, content.into(), None);
        if let (Some(version), Some(Some(file))) = (version, files.get_mut(path)) {
            file.version = version;
        }
    }

    /// Somebody else deletes a file, or a folder with everything in it.
    pub fn remove(&self, path: &str) {
        lock(&self.files).throw_away(path);
    }

    /// From now on, nothing that is deleted can come back.
    pub fn turn_trash_off(&self) {
        lock(&self.files).no_trash = true;
    }

    /// The next list is another one, whatever it is about.
    pub fn list_once(&self, answer: &str) {
        *lock(&self.instead) = Some(answer.to_owned());
    }

    pub fn rename(&self, from: &str, to: &str) {
        lock(&self.files).rename(from, to);
    }

    pub fn create_folder(&self, path: &str) {
        lock(&self.files).create_folder(path);
    }

    /// From now on, the server does not say what is at this path, or whether there is anything.
    pub fn close(&self, path: &str) {
        lock(&self.closed).push((path.to_owned(), StatusCode::FORBIDDEN));
    }

    /// From now on, nobody can move or rename this.
    pub fn fix(&self, path: &str) {
        lock(&self.fixed).push(path.to_owned());
    }

    pub fn unfix(&self) {
        lock(&self.fixed).clear();
    }

    /// The same for something that is broken on the disk of the server.
    pub fn break_it(&self, path: &str) {
        lock(&self.closed).push((path.to_owned(), StatusCode::INTERNAL_SERVER_ERROR));
    }

    /// Everything that is on the server. A folder has no content.
    pub fn all(&self) -> BTreeMap<String, Option<Bytes>> {
        lock(&self.files).all()
    }

    pub fn read(&self, path: &str) -> Option<Bytes> {
        lock(&self.files).get(path)?.as_ref().map(|file| file.part(0, file.size as usize))
    }

    /// The next requests that change something go wrong in this order.
    pub fn fail(&self, faults: impl IntoIterator<Item = Fault>) {
        lock(&self.faults).extend(faults);
    }

    pub fn fail_no_more(&self) {
        lock(&self.faults).clear();
    }

    /// Requests that changed something, such as `PUT /Letter.txt`, in order.
    pub fn changed(&self) -> Vec<String> {
        lock(&self.changed).clone()
    }

    /// Every request that wanted to change something, with the start of its content and the answer. For a test that fails.
    pub fn history(&self) -> Vec<String> {
        lock(&self.history).clone()
    }

    /// From now on nothing is answered, and running transfers stop. The connections stay open, as with a server whose
    /// network cable was pulled.
    pub fn fall_silent(&self) {
        self.silent.send_replace(true);
    }

    pub fn come_back(&self) {
        self.silent.send_replace(false);
    }

    /// The parts of this file that were asked for, in order.
    pub fn asked(&self, path: &str) -> Vec<Range<u64>> {
        lock(&self.asked).iter().filter(|(p, _)| p == path).map(|(_, range)| range.clone()).collect()
    }

    /// Bytes of content sent so far, for all files together.
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }

    /// How often a folder was listed.
    pub fn listed(&self) -> usize {
        self.listed.load(Ordering::Relaxed)
    }

    async fn wait_while_silent(&self) {
        let _ = self.silent.subscribe().wait_for(|silent| !silent).await;
    }
}

pub struct TestServer {
    pub control: Arc<Control>,
    address: SocketAddr,
}

impl TestServer {
    /// Runs until the process ends, on threads of its own, so a test may block.
    pub fn start(listen: SocketAddr) -> io::Result<Self> {
        Self::with(listen, Files::new())
    }

    fn with(listen: SocketAddr, files: Files) -> io::Result<Self> {
        let control = Arc::new(Control {
            files: Mutex::new(files),
            cloud: Mutex::default(),
            silent: watch::Sender::new(false),
            faults: Mutex::default(),
            asked: Mutex::default(),
            changed: Mutex::default(),
            history: Mutex::default(),
            sent: AtomicU64::new(0),
            listed: AtomicUsize::new(0),
            locks: Mutex::default(),
            makes_empty_files: AtomicBool::new(false),
            closed: Mutex::default(),
            fixed: Mutex::default(),
            room: Mutex::default(),
            instead: Mutex::default(),
        });
        let router = Router::new()
            .route("/control/silent", post(|State(c): State<Arc<Control>>| async move { c.fall_silent() }))
            .route("/control/back", post(|State(c): State<Arc<Control>>| async move { c.come_back() }))
            .route("/control/asked", get(asked))
            .route("/control/sha256", get(sha256))
            .merge(cloud::router())
            .fallback(serve)
            .with_state(control.clone());
        Ok(Self { control, address: run(listen, router)? })
    }

    /// On a free port that only this computer reaches.
    pub fn local() -> io::Result<Self> {
        Self::start(([127, 0, 0, 1], 0).into())
    }

    /// The same, without the invented files.
    pub fn empty() -> io::Result<Self> {
        Self::with(([127, 0, 0, 1], 0).into(), Files::empty())
    }

    pub fn address(&self) -> String {
        format!("http://{}", self.address)
    }
}

/// Serves until the process ends.
fn run(listen: SocketAddr, router: Router) -> io::Result<SocketAddr> {
    let listener = std::net::TcpListener::bind(listen)?;
    listener.set_nonblocking(true)?;
    let address = listener.local_addr()?;
    let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
    std::thread::spawn(move || {
        runtime.block_on(async {
            let listener = TcpListener::from_std(listener).expect("a listener of this process");
            axum::serve(listener, router).await
        })
    });
    Ok(address)
}

/// Different each time. Nobody has to guess it here.
fn invented() -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("invented-{:x}-{}", now.as_nanos(), COUNT.fetch_add(1, Ordering::Relaxed))
}

/// One value of a form, or of what follows the `?` in an address.
fn word(form: &str, name: &str) -> String {
    let value = form.split('&').find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='));
    percent_decode_str(&value.unwrap_or_default().replace('+', " ")).decode_utf8_lossy().into_owned()
}

/// One line for each part of the file that was asked for, for tests outside of this process.
async fn asked(State(control): State<Arc<Control>>, Query(file): Query<HashMap<String, String>>) -> String {
    let parts = control.asked(file.get("path").map_or("", String::as_str));
    parts.iter().fold(String::new(), |mut text, part| {
        let _ = writeln!(text, "{}-{}", part.start, part.end);
        text
    })
}

async fn sha256(State(control): State<Arc<Control>>, Query(file): Query<HashMap<String, String>>) -> Response {
    let found = file.get("path").and_then(|path| lock(&control.files).get(path).cloned().flatten());
    let Some(file) = found else { return StatusCode::NOT_FOUND.into_response() };
    let sum = tokio::task::spawn_blocking(move || checksum(&file)).await;
    sum.map_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response(), IntoResponse::into_response)
}

fn checksum(file: &File) -> String {
    let mut sum = Sha256::new();
    let mut at = 0;
    while at < file.size {
        let count = (file.size - at).min(1 << 20);
        sum.update(file.part(at, count as usize));
        at += count;
    }
    sum.finalize().iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// The path in an address, without a `/` at the end.
fn plain(address: &str) -> String {
    let path = percent_decode_str(address).decode_utf8_lossy().into_owned();
    if path == "/" { path } else { path.trim_end_matches('/').to_owned() }
}

async fn serve(State(control): State<Arc<Control>>, request: Request) -> Response {
    control.wait_while_silent().await;
    let path = plain(request.uri().path());
    if (path.starts_with(cloud::FILES) || path.starts_with(cloud::TRASH)) && !control.signed_in(request.headers()) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let method = request.method().as_str().to_owned();
    if matches!(method.as_str(), "PUT" | "DELETE" | "MKCOL" | "MOVE" | "COPY") {
        let to = request.headers().get("destination").and_then(|to| to.to_str().ok()).unwrap_or_default();
        // Apache knows a folder only by the slash at the end, in both addresses.
        let slashes = request.uri().path().ends_with('/') && to.ends_with('/');
        let old = path.starts_with(files::TRASH);
        if method == "MOVE" && !slashes && !old && matches!(lock(&control.files).get(&path), Some(None)) {
            return StatusCode::MOVED_PERMANENTLY.into_response();
        }
        let to = plain(to);
        if method == "MOVE" && lock(&control.fixed).contains(&path) {
            lock(&control.history).push(format!("{method} {path} {to} 403"));
            return StatusCode::FORBIDDEN.into_response();
        }
        let (known, line) = (control.clone(), format!("{method} {path} {to}"));
        let first = lock(&known.faults).front().copied();
        let slow = first == Some(Fault::SlowMove);
        if let Some(Fault::Busy(time)) = first {
            tokio::time::sleep(time).await;
        }
        let from = path.clone();
        let answer = change(control, &method, path, request).await;
        if slow {
            lock(&known.files).create_folder(&from);
            tokio::time::sleep(Duration::from_millis(500)).await;
            lock(&known.files).remove(&from);
        }
        lock(&known.history).push(format!("{line} {}", answer.status().as_u16()));
        return answer;
    }
    if let Some((_, status)) = lock(&control.closed).iter().find(|(closed, _)| *closed == path) {
        return status.into_response();
    }
    let missing = lock(&control.files).get(&path).is_none();
    // Whoever renews a lock that is not there gets no new one, and no file either.
    let new = missing && method == "LOCK" && !request.headers().contains_key("if");
    if new && control.makes_empty_files.load(Ordering::Relaxed) {
        control.write(&path, "");
        let answer = hold(&control, &method, path, request).await;
        return if answer.status() == StatusCode::OK { (StatusCode::CREATED, answer).into_response() } else { answer };
    }
    let Some(node) = lock(&control.files).get(&path).cloned() else { return StatusCode::NOT_FOUND.into_response() };
    if matches!(method.as_str(), "LOCK" | "UNLOCK") {
        return hold(&control, &method, path, request).await;
    }
    match (method.as_str(), node) {
        ("PROPFIND", node) => {
            let deep = request.headers().get("depth").is_none_or(|depth| depth != "0");
            list(&control, &path, &node, deep)
        }
        ("GET", Some(file)) => part(control, path, file, request.headers()),
        ("HEAD", Some(file)) => {
            ([(header::CONTENT_LENGTH, file.size.to_string()), (header::ETAG, file.mark())], ()).into_response()
        }
        ("OPTIONS", _) => {
            let allow = "OPTIONS, GET, HEAD, PROPFIND, PUT, DELETE, MKCOL, MOVE, COPY";
            let classes = if lock(&control.locks).is_some() { "1, 2, 3" } else { "1, 3" };
            [("dav", classes), ("allow", allow)].into_response()
        }
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

/// Locks a file for whoever asks, or takes the lock away.
async fn hold(control: &Control, method: &str, path: String, request: Request) -> Response {
    let headers = request.headers().clone();
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok()).unwrap_or_default().to_owned();
    let wish = axum::body::to_bytes(request.into_body(), usize::MAX).await.unwrap_or_default();
    let wish = String::from_utf8_lossy(&wish).into_owned();
    let mut guard = lock(&control.locks);
    let Some(locks) = guard.as_mut() else { return StatusCode::METHOD_NOT_ALLOWED.into_response() };
    let known = locks.get(&path).map(|(_, secret)| secret.clone());
    match (method, known) {
        ("UNLOCK", Some(secret)) if text("lock-token").contains(&secret) => {
            locks.remove(&path);
            drop(guard);
            lock(&control.files).touch(&path);
            StatusCode::NO_CONTENT.into_response()
        }
        ("LOCK", Some(secret)) if text("if").contains(&secret) => StatusCode::OK.into_response(),
        ("LOCK", None) if !wish.is_empty() => {
            let who = wish.split_once("owner>").and_then(|(_, rest)| rest.split_once('<')).map_or("", |(who, _)| who);
            let secret = format!("opaquelocktoken:{}", password());
            locks.insert(path.clone(), (who.to_owned(), secret.clone()));
            drop(guard);
            lock(&control.files).touch(&path);
            [("lock-token", format!("<{secret}>"))].into_response()
        }
        ("LOCK", Some(_)) => StatusCode::LOCKED.into_response(),
        _ => StatusCode::PRECONDITION_FAILED.into_response(),
    }
}

/// Ends the connection without an answer. This is the only way axum offers.
fn cut() -> ! {
    std::panic::resume_unwind(Box::new("the connection is cut"))
}

async fn change(control: Arc<Control>, method: &str, path: String, request: Request) -> Response {
    let fault = lock(&control.faults).pop_front().unwrap_or(Fault::None);
    if let Fault::Refused(status) = fault {
        return StatusCode::from_u16(status).unwrap_or(StatusCode::IM_A_TEAPOT).into_response();
    }
    let (parts, body) = request.into_parts();
    let text = |name: &str| parts.headers.get(name).and_then(|value| value.to_str().ok()).map(str::to_owned);
    let content = match axum::body::to_bytes(body, usize::MAX).await {
        Ok(content) => content,
        // Whoever sent this is gone. The old file stays.
        Err(_) => return StatusCode::BAD_REQUEST.into_response(),
    };
    // A server that became silent while the file arrived does not take it.
    control.wait_while_silent().await;
    let target = text("destination").and_then(|target| target.parse::<axum::http::Uri>().ok());
    let target = target.map(|target| plain(target.path()));
    if !control.allowed(&path, &parts.headers) || target.as_ref().is_some_and(|to| !control.allowed(to, &parts.headers))
    {
        return StatusCode::LOCKED.into_response();
    }
    if control.outdated(target.as_ref().unwrap_or(&path), &parts.headers) {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    let mut files = lock(&control.files);
    let mark = files.get(&path).and_then(|node| node.as_ref().map(File::mark));
    let exists = files.get(&path).is_some();
    if text("if-match").is_some_and(|wanted| Some(&wanted) != mark.as_ref())
        || (text("if-none-match").is_some() && exists)
    {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    let status = match method {
        "PUT" => {
            if !files.has_parent(&path) {
                return StatusCode::CONFLICT.into_response();
            }
            if matches!(files.get(&path), Some(None)) {
                return StatusCode::METHOD_NOT_ALLOWED.into_response();
            }
            let start = String::from_utf8_lossy(&content[..content.len().min(24)]).into_owned();
            lock(&control.history).push(format!("  content for {path}: {start}"));
            let content = if fault == Fault::HalfAFile { content.slice(..content.len() / 2) } else { content };
            files.put(&path, content, text("x-oc-mtime").and_then(|time| time.parse().ok()));
            if exists { StatusCode::NO_CONTENT } else { StatusCode::CREATED }
        }
        "MKCOL" => {
            if exists {
                return StatusCode::METHOD_NOT_ALLOWED.into_response();
            }
            if !files.has_parent(&path) {
                return StatusCode::CONFLICT.into_response();
            }
            files.create_folder(&path);
            StatusCode::CREATED
        }
        "DELETE" => {
            if !exists {
                return StatusCode::NOT_FOUND.into_response();
            }
            files.throw_away(&path);
            if let Some(locks) = lock(&control.locks).as_mut() {
                locks.remove(&path);
            }
            StatusCode::NO_CONTENT
        }
        "MOVE" if files.old(&path).is_some() => {
            // A real one says the same, whether it has worked or not.
            if fault != Fault::Nothing {
                files.restore(&path);
            }
            StatusCode::CREATED
        }
        _ => {
            let Some(target) = text("destination") else { return StatusCode::BAD_REQUEST.into_response() };
            let address = target.parse::<axum::http::Uri>().ok().map(|address| plain(address.path()));
            let Some(target) = address else { return StatusCode::BAD_REQUEST.into_response() };
            if !exists {
                return StatusCode::NOT_FOUND.into_response();
            }
            if !files.has_parent(&target) {
                return StatusCode::CONFLICT.into_response();
            }
            let there = files.get(&target).cloned();
            let mark = there.clone().flatten().map(|file| file.mark());
            let changed = text("if").is_some_and(|wanted| !mark.is_some_and(|mark| wanted.contains(&mark)));
            if changed || (there.is_some() && text("overwrite").as_deref() == Some("F")) {
                return StatusCode::PRECONDITION_FAILED.into_response();
            }
            files.remove(&target);
            files.rename(&path, &target);
            // As with Apache: the lock belongs to the file that is gone now.
            if let Some(locks) = lock(&control.locks).as_mut() {
                locks.remove(&target);
            }
            if there.is_some() { StatusCode::NO_CONTENT } else { StatusCode::CREATED }
        }
    };
    lock(&control.changed).push(format!("{method} {path}"));
    if matches!(fault, Fault::LostAnswer | Fault::HalfAFile) {
        drop(files);
        cut();
    }
    let mark = files.get(&path).and_then(|node| node.as_ref().map(File::mark));
    match mark {
        Some(mark) if method == "PUT" => (status, [(header::ETAG, mark)]).into_response(),
        _ => status.into_response(),
    }
}

fn list(control: &Control, path: &str, node: &Node, deep: bool) -> Response {
    let mut xml = String::from(
        r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:" xmlns:oc="http://owncloud.org/ns" xmlns:nc="http://nextcloud.org/ns">"#,
    );
    let locks = lock(&control.locks).clone().unwrap_or_default();
    let files = lock(&control.files);
    // Like in a Nextcloud, something new inside a folder changes the mark of the folder.
    let mark = (!deep && node.is_none()).then(|| files.changes());
    describe(&mut xml, &files, (path, node), (mark, *lock(&control.room)), locks.get(path));
    if deep && node.is_none() {
        control.listed.fetch_add(1, Ordering::Relaxed);
        for (path, node) in files.children(path) {
            describe(&mut xml, &files, (path, node), (None, None), locks.get(path));
        }
    }
    xml.push_str("</D:multistatus>");
    let xml = lock(&control.instead).take().unwrap_or(xml);
    (StatusCode::MULTI_STATUS, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response()
}

/// A Nextcloud writes every letter that is not a plain one as a number.
fn spelled(text: &str) -> String {
    let letter = |letter: char| match letter {
        '&' => "&amp;".to_owned(),
        '<' => "&lt;".to_owned(),
        letter if letter.is_ascii() => letter.to_string(),
        letter => format!("&#x{:X};", u32::from(letter)),
    };
    text.chars().map(letter).collect()
}

fn describe(
    xml: &mut String,
    files: &Files,
    (path, node): (&str, &Node),
    (mark, room): (Option<u64>, Option<(u64, u64)>),
    lock: Option<&(String, String)>,
) {
    let address = utf8_percent_encode(path, PATH);
    let end = if node.is_none() && path != "/" { "/" } else { "" };
    let kind = match node {
        None => {
            let mark = mark.map_or_else(String::new, |mark| format!("<D:getetag>\"{mark}\"</D:getetag>"));
            format!("<D:resourcetype><D:collection/></D:resourcetype>{mark}")
        }
        Some(file) => format!(
            "<D:resourcetype/><D:getcontentlength>{}</D:getcontentlength><D:getetag>{}</D:getetag>\
             <nc:upload_time>{}</nc:upload_time>",
            file.size,
            file.mark(),
            file.uploaded
        ),
    };
    let number = files.number(path).map_or_else(String::new, |number| format!("<oc:fileid>{number}</oc:fileid>"));
    let old = files.old(path).map_or_else(String::new, |old| {
        format!(
            "<oc:size>{}</oc:size><nc:trashbin-filename>{}</nc:trashbin-filename>\
             <nc:trashbin-original-location>{}</nc:trashbin-original-location>\
             <nc:trashbin-deletion-time>{}</nc:trashbin-deletion-time>",
            files.size(path),
            spelled(&old.name),
            spelled(&old.location),
            old.deleted
        )
    });
    let room = room.map_or_else(String::new, |(free, used)| {
        format!(
            "<D:quota-available-bytes>{free}</D:quota-available-bytes><D:quota-used-bytes>{used}</D:quota-used-bytes>"
        )
    });
    let lock = lock.map_or_else(String::new, |(who, secret)| {
        format!(
            "<D:lockdiscovery><D:activelock><D:owner>{who}</D:owner><D:locktoken><D:href>{secret}</D:href></D:locktoken>\
             </D:activelock></D:lockdiscovery>"
        )
    });
    let time = date(node.as_ref().map_or(1_798_718_400, |file| file.modified));
    let _ = write!(
        xml,
        "<D:response><D:href>{address}{end}</D:href><D:propstat><D:prop>{kind}{number}{old}{room}{lock}\
         <D:getlastmodified>{time}</D:getlastmodified></D:prop>\
         <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
    );
}

/// A time as HTTP writes it.
fn date(seconds: u64) -> String {
    httpdate::fmt_http_date(std::time::UNIX_EPOCH + Duration::from_secs(seconds))
}

fn part(control: Arc<Control>, path: String, file: File, headers: &HeaderMap) -> Response {
    let (size, mark) = (file.size, file.mark());
    if headers.get(header::IF_MATCH).is_some_and(|wanted| wanted.as_bytes() != mark.as_bytes()) {
        return StatusCode::PRECONDITION_FAILED.into_response();
    }
    let range =
        headers.get(header::RANGE).and_then(|range| range.to_str().ok()?.strip_prefix("bytes=")?.split_once('-'));
    let (status, range) = match range {
        None => (StatusCode::OK, 0..size),
        Some((start, end)) => {
            let start = start.parse().unwrap_or(0);
            let end = end.parse().map_or(size, |last: u64| (last + 1).min(size));
            if start >= end {
                return (StatusCode::RANGE_NOT_SATISFIABLE, [(header::CONTENT_RANGE, format!("bytes */{size}"))])
                    .into_response();
            }
            (StatusCode::PARTIAL_CONTENT, start..end)
        }
    };
    lock(&control.asked).push((path, range.clone()));
    let about = [
        (header::CONTENT_LENGTH, (range.end - range.start).to_string()),
        (header::CONTENT_RANGE, format!("bytes {}-{}/{size}", range.start, range.end.max(1) - 1)),
        (header::ACCEPT_RANGES, "bytes".to_owned()),
        (header::ETAG, mark),
    ];
    let pieces = futures_util::stream::unfold((control, file, range), |(control, file, range)| async move {
        if range.is_empty() {
            return None;
        }
        control.wait_while_silent().await;
        let piece = file.part(range.start, (range.end - range.start).min(PIECE) as usize);
        control.sent.fetch_add(piece.len() as u64, Ordering::Relaxed);
        let rest = range.start + piece.len() as u64..range.end;
        Some((Ok::<_, Infallible>(piece), (control, file, rest)))
    });
    (status, about, Body::from_stream(pieces)).into_response()
}
