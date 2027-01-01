//! The way to every server that speaks HTTP.
//!
//! OpenDAL hands over whole requests. This sends them in small pieces, counts what has left, and ends a connection on
//! which nothing moves any more. A limit for the whole transfer would be wrong: a big file may take hours.

use std::{
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt, stream};
use http::{HeaderName, HeaderValue, Method, Request, Response, header};
use opendal::{Buffer, Error, ErrorKind, HttpBody, HttpTransport, Result};

use crate::{PATIENCE, Progress};

/// What is sent at once.
const PIECE: usize = 128 * 1024;
/// A server that has received a big file may need a while to put it into its place.
const DIGESTION: Duration = Duration::from_secs(180);

#[derive(Clone)]
pub struct Transport {
    client: reqwest::Client,
    upload: Option<Arc<Extra>>,
}

/// What belongs to one single upload.
#[derive(Default)]
pub struct Extra {
    pub progress: Progress,
    /// Nextcloud and ownCloud keep the time of the file with this.
    pub modified: Option<SystemTime>,
    /// For WebDAV: the new file may only take the place of a file with this mark.
    pub only_if: Option<String>,
}

impl Transport {
    pub fn new() -> crate::Result<Self> {
        let client = reqwest::Client::builder()
            .connect_timeout(PATIENCE)
            .pool_max_idle_per_host(4)
            .user_agent(concat!("Mountli/", env!("CARGO_PKG_VERSION")));
        #[cfg(target_os = "android")]
        let client = client.tls_certs_only(
            crate::certificates::TRUSTED.iter().filter_map(|trusted| reqwest::Certificate::from_der(trusted).ok()),
        );
        let client = client.build().map_err(|error| crate::Error::Here(error.to_string()))?;
        Ok(Self { client, upload: None })
    }

    pub fn with(&self, extra: Extra) -> Self {
        Self { client: self.client.clone(), upload: Some(Arc::new(extra)) }
    }

    fn headers(&self, request: &mut http::request::Parts) {
        let Some(extra) = &self.upload else { return };
        if request.method == Method::PUT
            && let Some(time) = extra.modified.and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        {
            request.headers.insert(HeaderName::from_static("x-oc-mtime"), time.as_secs().into());
        }
        if request.method.as_str() == "MOVE"
            && let Some(mark) = &extra.only_if
            && let Some(target) = request.headers.get("destination").and_then(|target| target.to_str().ok())
            && let Ok(value) = HeaderValue::from_str(&format!("<{target}> ([{mark}])"))
        {
            request.headers.insert(HeaderName::from_static("if"), value);
        }
    }
}

/// When something last moved.
#[derive(Clone)]
struct Pulse(Arc<Mutex<(Instant, Duration)>>);

impl Pulse {
    fn new() -> Self {
        Self(Arc::new(Mutex::new((Instant::now(), PATIENCE))))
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

impl HttpTransport for Transport {
    async fn fetch(&self, request: Request<Buffer>) -> Result<Response<HttpBody>> {
        let (mut parts, body) = request.into_parts();
        self.headers(&mut parts);
        let url = reqwest::Url::parse(&parts.uri.to_string())
            .map_err(|_| Error::new(ErrorKind::ConfigInvalid, "this is not an address"))?;
        let head = parts.method == Method::HEAD;
        // A question can have content as well, but it is not part of the file.
        let counts = [Method::PUT, Method::POST, Method::PATCH].contains(&parts.method);
        let pulse = Pulse::new();
        let mut request = self.client.request(parts.method, url);
        if body.len() > PIECE {
            parts.headers.insert(header::CONTENT_LENGTH, body.len().into());
            request = request.body(self.pieces(body, pulse.clone()));
        } else if !body.is_empty() {
            if let Some(extra) = self.upload.as_ref().filter(|_| counts) {
                extra.progress.add(body.len() as u64);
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
        let pieces = stream::unfold(Some(Box::pin(answer.bytes_stream())), |pieces| async {
            let mut pieces = pieces?;
            match tokio::time::timeout(PATIENCE, pieces.next()).await {
                Ok(None) => None,
                Ok(Some(Ok(piece))) => Some((Ok(piece), Some(pieces))),
                Ok(Some(Err(error))) => Some((Err(broken(error)), None)),
                Err(_) => Some((Err(silent()), None)),
            }
        });
        let pieces = Box::pin(pieces.try_filter(|piece| std::future::ready(!piece.is_empty())).map_ok(Buffer::from));
        response
            .body(HttpBody::new(pieces, length))
            .map_err(|error| Error::new(ErrorKind::Unexpected, "the answer makes no sense").set_source(error))
    }
}

impl Transport {
    fn pieces(&self, body: Buffer, pulse: Pulse) -> reqwest::Body {
        let progress = self.upload.as_ref().map(|extra| extra.progress.clone());
        reqwest::Body::wrap_stream(stream::unfold(body, move |mut body| {
            let (pulse, progress) = (pulse.clone(), progress.clone());
            async move {
                if body.is_empty() {
                    return None;
                }
                let piece = body.split_to(body.len().min(PIECE)).to_bytes();
                pulse.beat(if body.is_empty() { DIGESTION } else { PATIENCE });
                if let Some(progress) = progress {
                    progress.add(piece.len() as u64);
                }
                Some((Ok::<Bytes, std::io::Error>(piece), body))
            }
        }))
    }
}
