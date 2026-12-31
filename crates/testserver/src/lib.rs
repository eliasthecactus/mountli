//! A WebDAV server for tests. It invents its files, remembers which parts were asked for, and can fall silent in the
//! middle of a transfer, which is what a real server never does on request.

pub mod content;

use std::{
    collections::HashMap,
    convert::Infallible,
    fmt::Write as _,
    io,
    net::SocketAddr,
    ops::Range,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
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

const PIECE: u64 = 64 * 1024;
const PATH: &AsciiSet =
    &CONTROLS.add(b' ').add(b'"').add(b'#').add(b'%').add(b'<').add(b'>').add(b'?').add(b'`').add(b'&');

pub struct Control {
    sizes: HashMap<String, Option<u64>>,
    order: Vec<String>,
    silent: watch::Sender<bool>,
    asked: Mutex<Vec<(String, Range<u64>)>>,
    sent: AtomicU64,
    listed: AtomicUsize,
}

impl Control {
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
        self.asked.lock().expect("no panic").iter().filter(|(p, _)| p == path).map(|(_, range)| range.clone()).collect()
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
        let items = content::items();
        let control = Arc::new(Control {
            order: items.iter().map(|item| item.path.clone()).collect(),
            sizes: items.into_iter().map(|item| (item.path, item.size)).collect(),
            silent: watch::Sender::new(false),
            asked: Mutex::default(),
            sent: AtomicU64::new(0),
            listed: AtomicUsize::new(0),
        });
        let listener = std::net::TcpListener::bind(listen)?;
        listener.set_nonblocking(true)?;
        let address = listener.local_addr()?;
        let router = Router::new()
            .route("/control/silent", post(|State(c): State<Arc<Control>>| async move { c.fall_silent() }))
            .route("/control/back", post(|State(c): State<Arc<Control>>| async move { c.come_back() }))
            .route("/control/asked", get(asked))
            .route("/control/sha256", get(sha256))
            .fallback(serve)
            .with_state(control.clone());
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        std::thread::spawn(move || {
            runtime.block_on(async {
                let listener = TcpListener::from_std(listener).expect("a listener of this process");
                axum::serve(listener, router).await
            })
        });
        Ok(Self { control, address })
    }

    /// On a free port that only this computer reaches.
    pub fn local() -> io::Result<Self> {
        Self::start(([127, 0, 0, 1], 0).into())
    }

    pub fn address(&self) -> String {
        format!("http://{}", self.address)
    }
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
    let Some((path, Some(size))) = file.get("path").and_then(|path| Some((path.clone(), *control.sizes.get(path)?)))
    else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let sum = tokio::task::spawn_blocking(move || sum(&path, size)).await;
    sum.map_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response(), IntoResponse::into_response)
}

/// The checksum of an invented file.
pub fn sum(path: &str, size: u64) -> String {
    let mut sum = Sha256::new();
    let mut piece = vec![0; 1 << 20];
    let mut at = 0;
    while at < size {
        let count = (size - at).min(piece.len() as u64) as usize;
        content::fill(path, at, &mut piece[..count]);
        sum.update(&piece[..count]);
        at += count as u64;
    }
    sum.finalize().iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

async fn serve(State(control): State<Arc<Control>>, request: Request) -> Response {
    control.wait_while_silent().await;
    let path = percent_decode_str(request.uri().path()).decode_utf8_lossy().into_owned();
    let path = if path == "/" { path } else { path.trim_end_matches('/').to_owned() };
    let Some(size) = (if path == "/" { Some(None) } else { control.sizes.get(&path).copied() }) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    match (request.method().as_str(), size) {
        ("PROPFIND", _) => {
            let deep = request.headers().get("depth").is_none_or(|depth| depth != "0");
            list(&control, &path, size, deep)
        }
        ("GET", Some(size)) => part(control, path, size, request.headers()),
        ("HEAD", Some(size)) => ([(header::CONTENT_LENGTH, size)], ()).into_response(),
        ("OPTIONS", _) => [("dav", "1"), ("allow", "OPTIONS, GET, HEAD, PROPFIND")].into_response(),
        _ => StatusCode::METHOD_NOT_ALLOWED.into_response(),
    }
}

fn list(control: &Control, path: &str, size: Option<u64>, deep: bool) -> Response {
    let mut xml = String::from(r#"<?xml version="1.0" encoding="utf-8"?><D:multistatus xmlns:D="DAV:">"#);
    describe(&mut xml, path, size);
    if deep && size.is_none() {
        control.listed.fetch_add(1, Ordering::Relaxed);
        let start = if path == "/" { "/".to_owned() } else { format!("{path}/") };
        let inside =
            |child: &&String| child.strip_prefix(&start).is_some_and(|name| !name.is_empty() && !name.contains('/'));
        for child in control.order.iter().filter(inside) {
            describe(&mut xml, child, control.sizes[child]);
        }
    }
    xml.push_str("</D:multistatus>");
    (StatusCode::MULTI_STATUS, [(header::CONTENT_TYPE, "application/xml; charset=utf-8")], xml).into_response()
}

fn describe(xml: &mut String, path: &str, size: Option<u64>) {
    let address = utf8_percent_encode(path, PATH);
    let end = if size.is_none() && path != "/" { "/" } else { "" };
    let kind = match size {
        None => "<D:resourcetype><D:collection/></D:resourcetype>".to_owned(),
        Some(size) => format!(
            "<D:resourcetype/><D:getcontentlength>{size}</D:getcontentlength><D:getetag>\"1-{size}\"</D:getetag>"
        ),
    };
    let _ = write!(
        xml,
        "<D:response><D:href>{address}{end}</D:href><D:propstat><D:prop>{kind}\
         <D:getlastmodified>Thu, 31 Dec 2026 12:00:00 GMT</D:getlastmodified></D:prop>\
         <D:status>HTTP/1.1 200 OK</D:status></D:propstat></D:response>"
    );
}

fn part(control: Arc<Control>, path: String, size: u64, headers: &HeaderMap) -> Response {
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
    control.asked.lock().expect("no panic").push((path.clone(), range.clone()));
    let about = [
        (header::CONTENT_LENGTH, (range.end - range.start).to_string()),
        (header::CONTENT_RANGE, format!("bytes {}-{}/{size}", range.start, range.end.max(1) - 1)),
        (header::ACCEPT_RANGES, "bytes".to_owned()),
        (header::ETAG, format!("\"1-{size}\"")),
    ];
    let pieces = futures_util::stream::unfold((control, path, range), |(control, path, range)| async move {
        if range.is_empty() {
            return None;
        }
        control.wait_while_silent().await;
        let mut piece = vec![0; (range.end - range.start).min(PIECE) as usize];
        content::fill(&path, range.start, &mut piece);
        control.sent.fetch_add(piece.len() as u64, Ordering::Relaxed);
        let rest = range.start + piece.len() as u64..range.end;
        Some((Ok::<_, Infallible>(Bytes::from(piece)), (control, path, rest)))
    });
    (status, about, Body::from_stream(pieces)).into_response()
}
