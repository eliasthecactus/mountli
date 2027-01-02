//! The way to every server that speaks HTTP.
//!
//! OpenDAL hands over whole requests. This sends them in small pieces, counts what has left, and ends a connection on
//! which nothing moves any more. A limit for the whole transfer would be wrong: a big file may take hours.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use bytes::Bytes;
use futures_util::{FutureExt, StreamExt, TryStreamExt, future::BoxFuture, stream};
use http::{HeaderName, HeaderValue, Method, Request, Response, header};
use opendal::{Buffer, Error, ErrorKind, HttpBody, HttpTransport, Result};

use crate::{PATIENCE, Progress, documents, items, oauth::Tokens, sharepoint::Library};

/// What is sent at once.
const PIECE: usize = 128 * 1024;
/// A server that has received a big file may need a while to put it into its place, and so does a folder with a lot in it
/// that moves or goes.
pub const DIGESTION: Duration = Duration::from_secs(180);
/// A small server at home that is busy. Whoever gives up too early says that it is gone, and sends everything again.
pub const BUSY: Duration = Duration::from_secs(60);
/// Half a minute, and up to one and a half more, because Dropbox spreads its answers.
const LISTENING: Duration = Duration::from_secs(150);
/// OpenDAL signs with this where the real key changes every hour, and it is replaced right before a request leaves.
pub const LATER: &str = "mountli";
/// Answers that only matter for a login are short.
const SMALL: usize = 64 * 1024;
/// WebDAV lists a folder in one single answer. This is enough for some hundred thousand files.
const LONGEST_LIST: usize = 256 << 20;
/// More than enough for a server that has moved.
const DETOURS: usize = 5;

#[derive(Clone)]
pub struct Transport {
    client: reqwest::Client,
    upload: Option<Arc<Extra>>,
    tokens: Option<Arc<Tokens>>,
    /// Instead of the OneDrive of the person who signed in.
    library: Option<Arc<Library>>,
}

/// What belongs to one single upload or move.
#[derive(Default)]
pub struct Extra {
    pub progress: Progress,
    /// Nextcloud and ownCloud keep the time of the file with this.
    pub modified: Option<SystemTime>,
    /// For WebDAV: the new file may only take the place of a file with this mark.
    pub only_if: Option<String>,
    /// For WebDAV: a folder moves, and some servers only know one by the slash at the end of its address.
    pub folder: bool,
    /// For WebDAV: this device has locked the file that changes, and this proves it.
    pub token: Option<String>,
    /// For Google: what gets another name is a document, and its name has a different end there.
    pub document: bool,
}

fn client() -> reqwest::ClientBuilder {
    let client = reqwest::Client::builder()
        .connect_timeout(PATIENCE)
        .redirect(reqwest::redirect::Policy::custom(|detour| {
            let from = detour.previous().last();
            if from.is_some_and(|from| fine(from, detour.url())) && detour.previous().len() <= DETOURS {
                detour.follow()
            } else {
                detour.stop()
            }
        }))
        .pool_max_idle_per_host(4)
        .user_agent(concat!("Mountli/", env!("CARGO_PKG_VERSION")));
    #[cfg(target_os = "android")]
    let client = client.tls_certs_only(
        crate::certificates::TRUSTED.iter().filter_map(|trusted| reqwest::Certificate::from_der(trusted).ok()),
    );
    client
}

/// A server may send Mountli to another address, and the same question and even the content of a file then go there. That
/// must not be a device at home that only trusts this network, and nothing that was encrypted goes on in the open.
fn fine(from: &reqwest::Url, to: &reqwest::Url) -> bool {
    to.scheme() == "https" || (from.scheme() == "http" && to.scheme() == "http" && from.host() == to.host())
}

/// For logins. It goes nowhere else when a server says so, because it carries secrets.
pub fn careful() -> crate::Result<reqwest::Client> {
    let client = client().redirect(reqwest::redirect::Policy::none()).build();
    client.map_err(|error| crate::Error::Here(error.to_string()))
}

/// A question with a short answer. The error says nothing about the address.
pub async fn small(request: reqwest::RequestBuilder) -> crate::Result<(http::StatusCode, Vec<u8>)> {
    let answer = request.send().await.map_err(lost)?;
    Ok((answer.status(), read(answer).await?))
}

pub async fn read(answer: reqwest::Response) -> crate::Result<Vec<u8>> {
    read_up_to(answer, SMALL).await
}

pub async fn read_up_to(mut answer: reqwest::Response, most: usize) -> crate::Result<Vec<u8>> {
    let mut body = Vec::new();
    while let Some(piece) = answer.chunk().await.map_err(lost)? {
        body.extend_from_slice(&piece);
        if body.len() > most {
            return Err(crate::Error::Unreachable("the answer is far too long".to_owned()));
        }
    }
    Ok(body)
}

/// `reqwest` would say the whole address.
pub fn lost(_: reqwest::Error) -> crate::Error {
    crate::Error::Unreachable("the connection failed".to_owned())
}

pub fn base64(bytes: &[u8]) -> String {
    const SIGNS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for three in bytes.chunks(3) {
        let bits = three.iter().fold(0_u32, |bits, byte| bits << 8 | u32::from(*byte)) << (8 * (3 - three.len()));
        for place in 0..4 {
            let sign = SIGNS[(bits >> (18 - 6 * place)) as usize & 63] as char;
            out.push(if place <= three.len() { sign } else { '=' });
        }
    }
    out
}

impl Transport {
    pub fn new(tokens: Option<Arc<Tokens>>) -> crate::Result<Self> {
        let client = client().build().map_err(|error| crate::Error::Here(error.to_string()))?;
        Ok(Self { client, upload: None, tokens, library: None })
    }

    pub fn with(&self, extra: Extra) -> Self {
        Self { upload: Some(Arc::new(extra)), ..self.clone() }
    }

    pub fn inside(self, library: Library) -> Self {
        Self { library: Some(Arc::new(library)), ..self }
    }

    /// For Swift, which has a key in a header of its own. Nobody would take it out on the way to another server.
    pub fn staying(self) -> crate::Result<Self> {
        Ok(Self { client: careful()?, ..self })
    }

    fn headers(&self, request: &mut http::request::Parts) {
        let Some(extra) = &self.upload else { return };
        if request.method == Method::PUT
            && let Some(time) = extra.modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        {
            request.headers.insert(HeaderName::from_static("x-oc-mtime"), time.as_secs().into());
        }
        if request.method.as_str() == "MOVE"
            && extra.folder
            && let Some(target) = request.headers.get("destination").and_then(|target| target.to_str().ok())
            && let Ok(value) = HeaderValue::from_str(&format!("{}/", target.trim_end_matches('/')))
        {
            request.headers.insert(HeaderName::from_static("destination"), value);
        }
        if request.method.as_str() == "MOVE"
            && let Some(mark) = &extra.only_if
            && let Some(target) = request.headers.get("destination").and_then(|target| target.to_str().ok())
            && let Ok(value) = HeaderValue::from_str(&format!("<{target}> ([{mark}])"))
        {
            request.headers.insert(HeaderName::from_static("if"), value);
        }
        if let Some(token) = extra.token.as_ref().filter(|_| matches!(request.method.as_str(), "PUT" | "MOVE"))
            && let Some(value) = proven(&request.headers, &request.uri, token)
        {
            request.headers.insert(HeaderName::from_static("if"), value);
        }
    }
}

/// A condition for the file that is about to change, with the proof that it is locked by this device.
fn proven(headers: &http::HeaderMap, uri: &http::Uri, token: &str) -> Option<HeaderValue> {
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let proof = match text("if") {
        Some(condition) => condition.replacen('(', &format!("(<{token}> "), 1),
        None => format!("<{}> (<{token}>)", text("destination").map_or_else(|| uri.to_string(), str::to_owned)),
    };
    HeaderValue::from_str(&proof).ok()
}

/// When something last moved.
#[derive(Clone)]
struct Pulse(Arc<Mutex<(Instant, Duration)>>);

impl Pulse {
    fn new(patience: Duration) -> Self {
        Self(Arc::new(Mutex::new((Instant::now(), patience))))
    }

    /// From now on, silence is allowed for this long.
    fn beat(&self, patience: Duration) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = (Instant::now(), patience);
    }

    async fn stopped(&self) {
        loop {
            let (last, patience) = *self.0.lock().unwrap_or_else(PoisonError::into_inner);
            match patience.checked_sub(last.elapsed()) {
                Some(rest) if !rest.is_zero() => tokio::time::sleep(rest).await,
                _ => return,
            }
        }
    }
}

fn silent() -> Error {
    Error::new(ErrorKind::Unexpected, "the server does not answer").set_temporary()
}

/// Without the address, which would end up in the log.
fn broken(error: reqwest::Error) -> Error {
    Error::new(ErrorKind::Unexpected, "the connection failed").set_source(error.without_url()).set_temporary()
}

/// A login that is over stops everything, and everything else is tried again later.
fn no_key(error: crate::Error) -> Error {
    match error {
        crate::Error::Login => Error::new(ErrorKind::PermissionDenied, "the service does not accept the login"),
        error => Error::new(ErrorKind::Unexpected, error.to_string()).set_temporary(),
    }
}

/// Nothing in there can be found or lost before the library itself is known.
fn no_library(error: crate::Error) -> Error {
    match error {
        crate::Error::Absent => {
            Error::new(ErrorKind::ConfigInvalid, "there is no library of SharePoint at this address that you can open")
        }
        crate::Error::Address(why) => Error::new(ErrorKind::ConfigInvalid, why),
        crate::Error::Refused(why) => Error::new(ErrorKind::Unsupported, why),
        error => no_key(error),
    }
}

impl HttpTransport for Transport {
    async fn fetch(&self, request: Request<Buffer>) -> Result<Response<HttpBody>> {
        let (mut parts, mut body) = request.into_parts();
        self.headers(&mut parts);
        let mut url = reqwest::Url::parse(&parts.uri.to_string())
            .map_err(|_| Error::new(ErrorKind::ConfigInvalid, "this is not an address"))?;
        if parts.method.as_str() == "MOVE" && self.upload.as_ref().is_some_and(|extra| extra.folder) {
            url.set_path(&format!("{}/", url.path().trim_end_matches('/')));
        }
        let Some(tokens) = &self.tokens else { return self.send(parts, url, body).await };
        if let Some(library) = &self.library {
            url = library.aim(url, self).await.map_err(no_library)?;
        }
        let mut url = documents::question(url);
        if parts.method == Method::PATCH
            && body.len() <= SMALL
            && let document = self.upload.as_ref().is_some_and(|extra| extra.document)
            && let Some(change) = documents::change(&mut url, &body.to_bytes(), document)
        {
            parts.headers.remove(header::CONTENT_LENGTH);
            body = change.into();
        }
        let asked = url.clone();
        let url = tokens.aim(url);
        // Some addresses carry their permission in themselves, and a key would be wrong there.
        let signed = parts.headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()?.split(' ').nth(1));
        if signed != Some(LATER) {
            return self.send(parts, url, body).await;
        }
        if !Tokens::belong_to(&asked) {
            return Err(Error::new(ErrorKind::Unexpected, "the service names an address that is not its own"));
        }
        let mut refused = None;
        loop {
            let key = tokens.key(refused.as_deref()).await.map_err(no_key)?;
            let mut value = HeaderValue::from_str(&format!("Bearer {key}"))
                .map_err(|_| Error::new(ErrorKind::Unexpected, "the service gave a key that makes no sense"))?;
            value.set_sensitive(true);
            parts.headers.insert(header::AUTHORIZATION, value);
            let answer = self.send(parts.clone(), url.clone(), body.clone()).await?;
            if answer.status() == http::StatusCode::FORBIDDEN
                && let Some(doubt) = documents::doubt(&asked)
                && let Ok(about) = self.about(doubt).await
                && let Some(page) = documents::content(&about, &parts.headers)
            {
                return Ok(page);
            }
            if answer.status() != http::StatusCode::UNAUTHORIZED {
                return if answer.status().is_success() && items::concerns(&url) {
                    tidy(answer).await
                } else {
                    Ok(answer)
                };
            }
            // A service can take a key back before its time. Once, a new one is worth a try.
            if refused.is_some() {
                return Err(no_key(crate::Error::Login));
            }
            refused = Some(key);
            if let Some(extra) = &self.upload {
                extra.progress.restart();
            }
        }
    }
}

async fn tidy(answer: Response<HttpBody>) -> Result<Response<HttpBody>> {
    let (mut parts, mut body) = answer.into_parts();
    let body = body.to_buffer().await?.to_bytes();
    let body = items::only_files(&body).map_or(body, Into::into);
    let length = body.len() as u64;
    parts.headers.remove(header::CONTENT_ENCODING);
    parts.headers.insert(header::CONTENT_LENGTH, length.into());
    let pieces = stream::iter([Ok(Buffer::from(body))]);
    Ok(Response::from_parts(parts, HttpBody::new(pieces, Some(length))))
}

impl Transport {
    fn about(&self, url: reqwest::Url) -> BoxFuture<'_, Result<serde_json::Value>> {
        async move {
            let request = Request::get(url.as_str()).header(header::AUTHORIZATION, format!("Bearer {LATER}"));
            let request = request.body(Buffer::new());
            let request = request.map_err(|_| Error::new(ErrorKind::Unexpected, "this is not an address"))?;
            let answer = self.fetch(request).await?.into_body().to_buffer().await?;
            serde_json::from_slice(&answer.to_bytes())
                .map_err(|_| Error::new(ErrorKind::Unexpected, "the answer makes no sense"))
        }
        .boxed()
    }

    async fn send(
        &self,
        mut parts: http::request::Parts,
        url: reqwest::Url,
        body: Buffer,
    ) -> Result<Response<HttpBody>> {
        let head = parts.method == Method::HEAD;
        // A question can have content as well, but it is not part of the file.
        let counts = [Method::PUT, Method::POST, Method::PATCH].contains(&parts.method);
        let patience = match parts.method.as_str() {
            "MOVE" | "COPY" | "DELETE" => DIGESTION,
            "PUT" | "MKCOL" => BUSY,
            // This one only answers when something happens.
            _ if url.path().ends_with("/longpoll") => LISTENING,
            _ => PATIENCE,
        };
        let most = if parts.method.as_str() == "PROPFIND" { LONGEST_LIST } else { usize::MAX };
        let pulse = Pulse::new(patience);
        let mut request = self.client.request(parts.method, url);
        if body.len() > PIECE {
            parts.headers.insert(header::CONTENT_LENGTH, body.len().into());
            request = request.body(self.pieces(body, pulse.clone()));
        } else if !body.is_empty() {
            if let Some(extra) = self.upload.as_ref().filter(|_| counts) {
                extra.progress.turn(body.len(), || pulse.beat(PATIENCE)).await;
                extra.progress.add(body.len() as u64);
                pulse.beat(patience);
            }
            request = request.body(body.to_bytes());
        }
        let answer = tokio::select! {
            answer = request.headers(parts.headers).send() => answer.map_err(broken)?,
            () = pulse.stopped() => return Err(silent()),
        };

        // The answer to HEAD says how long the content would be, and brings none.
        let encoded = answer.headers().contains_key(header::CONTENT_ENCODING);
        let length = if head || encoded { None } else { answer.content_length() };
        let mut response = Response::builder().status(answer.status()).extension(parts.uri);
        if let Some(headers) = response.headers_mut() {
            *headers = answer.headers().clone();
        }
        let pieces = stream::unfold(Some((Box::pin(answer.bytes_stream()), most)), |pieces| async {
            let (mut pieces, left) = pieces?;
            match tokio::time::timeout(PATIENCE, pieces.next()).await {
                Ok(None) => None,
                Ok(Some(Ok(piece))) => match left.checked_sub(piece.len()) {
                    Some(left) => Some((Ok(piece), Some((pieces, left)))),
                    None => Some((Err(Error::new(ErrorKind::Unsupported, "the list of files is too long")), None)),
                },
                Ok(Some(Err(error))) => Some((Err(broken(error)), None)),
                Err(_) => Some((Err(silent()), None)),
            }
        });
        let pieces = Box::pin(pieces.try_filter(|piece| std::future::ready(!piece.is_empty())).map_ok(Buffer::from));
        response
            .body(HttpBody::new(pieces, length))
            .map_err(|error| Error::new(ErrorKind::Unexpected, "the answer makes no sense").set_source(error))
    }

    fn pieces(&self, body: Buffer, pulse: Pulse) -> reqwest::Body {
        let progress = self.upload.as_ref().map(|extra| extra.progress.clone());
        reqwest::Body::wrap_stream(stream::unfold(body, move |mut body| {
            let (pulse, progress) = (pulse.clone(), progress.clone());
            async move {
                if body.is_empty() {
                    return None;
                }
                let piece = body.split_to(body.len().min(PIECE)).to_bytes();
                if let Some(progress) = progress {
                    // Whoever waits for a turn is not silent.
                    progress.turn(piece.len(), || pulse.beat(PATIENCE)).await;
                    progress.add(piece.len() as u64);
                }
                pulse.beat(if body.is_empty() { DIGESTION } else { PATIENCE });
                Some((Ok::<Bytes, std::io::Error>(piece), body))
            }
        }))
    }
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };

    use super::{base64, client, fine};

    #[test]
    fn a_detour_never_ends_in_the_open_or_at_home() {
        for (from, to, follow) in [
            ("http://nas.local/a", "http://nas.local/b", true),
            ("http://nas.local/a", "http://nas.local:5000/b", true),
            ("http://example.ch/a", "https://www.example.ch/a", true),
            ("https://example.ch/a", "https://files.example.ch/a", true),
            ("https://example.ch/a", "http://example.ch/a", false),
            ("https://example.ch/a", "http://192.168.1.1/reboot", false),
            ("http://nas.local/a", "http://192.168.1.1/reboot", false),
        ] {
            let parse = |text| reqwest::Url::parse(text).unwrap();
            assert_eq!(fine(&parse(from), &parse(to)), follow, "{from} {to}");
        }
    }

    #[tokio::test]
    async fn a_server_cannot_send_a_change_to_another_one() {
        let (server, other) =
            (TcpListener::bind("127.0.0.1:0").await.unwrap(), TcpListener::bind("127.0.0.1:0").await.unwrap());
        let (port, elsewhere) = (server.local_addr().unwrap().port(), other.local_addr().unwrap().port());
        let places = [format!("http://127.0.0.1:{port}/b"), format!("http://localhost:{elsewhere}/c")];
        tokio::spawn(async move {
            for place in places {
                let (mut stream, _) = server.accept().await.unwrap();
                let mut head = [0; 1000];
                let _ = stream.read(&mut head).await;
                let answer = format!(
                    "HTTP/1.1 307 Elsewhere\r\nLocation: {place}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                );
                stream.write_all(answer.as_bytes()).await.unwrap();
            }
        });
        let asked = client().build().unwrap().put(format!("http://127.0.0.1:{port}/a")).body("secret").send();
        let answer = asked.await.unwrap();
        assert_eq!((answer.status().as_u16(), answer.url().path()), (307, "/b"), "the first one is fine");
        let nobody = tokio::time::timeout(std::time::Duration::from_millis(300), other.accept()).await;
        assert!(nobody.is_err(), "the other server must not hear anything");
    }

    #[test]
    fn a_key_is_written_as_google_wants_it() {
        for (plain, written) in [("", ""), ("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(base64(plain.as_bytes()), written);
        }
    }
}
