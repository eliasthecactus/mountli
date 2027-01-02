//! Earlier versions of a file at Dropbox, Google Drive and OneDrive.
//!
//! OpenDAL lists them for OneDrive but cannot read them there, reads them for Google but has no list, and knows none at
//! Dropbox. So all three are asked here, in the way that their documentation describes.

use std::time::{Duration, SystemTime};

use futures_util::{StreamExt, stream};
use http::{Request, Response, StatusCode, header, request::Builder};
use opendal::{
    Buffer, HttpBody, HttpTransport,
    raw::{Timestamp, oio::ReadStream},
};
use serde_json::{Value, json};
use url::Url;

use crate::{
    Error, Pieces, Provider, Result, dropbox,
    http::{Extra, LATER, Transport},
    versions::{Version, sorted},
    watch::Heard,
};

pub const ONEDRIVE: &str = "https://graph.microsoft.com/v1.0/me/drive";
pub const GOOGLE: &str = "https://www.googleapis.com/drive/v3/files";
const GOOGLE_NEWS: &str = "https://www.googleapis.com/drive/v3/changes";
pub const FOLDER: &str = "application/vnd.google-apps.folder";
/// Google starts with the oldest one, so the end of the list matters. It has at most 200 that stay forever, and those
/// of the last 30 days.
pub const PAGES: usize = 20;
/// Questions that are asked at the same time.
pub const AT_ONCE: usize = 8;

#[derive(Clone, Debug)]
pub struct Drive {
    pub provider: Provider,
    transport: Transport,
    /// The folder of the location.
    folder: String,
}

impl Drive {
    pub fn new(provider: Provider, transport: Transport, folder: String) -> Self {
        Self { provider, transport, folder }
    }

    /// Without the one from now.
    pub async fn list(&self, file: &str) -> Result<Vec<Version>> {
        let versions = match self.provider {
            Provider::Dropbox => self.of_dropbox(file).await?,
            Provider::GoogleDrive => self.of_google(file).await?,
            _ => self.of_onedrive(file).await?,
        };
        Ok(sorted(versions))
    }

    pub async fn stream(&self, file: &str, version: &Version) -> Result<Pieces> {
        let request = match self.provider {
            // A version has a name of its own there, whatever the file is called today.
            Provider::Dropbox => {
                let question = json!({ "path": format!("rev:{}", version.id) });
                dropbox::content("download", &question).header(header::CONTENT_LENGTH, 0)
            }
            Provider::GoogleDrive => {
                let now = self.google_file(file).await?;
                let id = now["id"].as_str().ok_or_else(nonsense)?;
                let url = address(GOOGLE, &[id, "revisions", &version.id], &[("alt", "media")])?;
                Request::get(url.as_str())
            }
            _ => {
                let id = self.onedrive_file(file).await?;
                let url = address(ONEDRIVE, &["items", &id, "versions", &version.id, "content"], &[])?;
                Request::get(url.as_str())
            }
        };
        Ok(pieces(self.send(request, Buffer::new()).await?.into_body(), None))
    }

    async fn of_dropbox(&self, file: &str) -> Result<Vec<Version>> {
        let question = json!({ "path": self.dropbox_path(file), "mode": "path", "limit": 100 });
        let answer = self.ask_dropbox("list_revisions", &question).await?;
        // The newest one comes first, and is the file itself.
        let now = usize::from(answer["is_deleted"] != json!(true));
        let found = list(&answer, "entries")?.iter().skip(now);
        Ok(found.filter_map(|item| version(item, "rev", "server_modified")).collect())
    }

    async fn of_onedrive(&self, file: &str) -> Result<Vec<Version>> {
        let id = self.onedrive_file(file).await?;
        let mut url = address(ONEDRIVE, &["items", &id, "versions"], &[])?;
        url.set_query(Some("$select=id,size,lastModifiedDateTime"));
        let answer = self.ask(Request::get(url.as_str()), Buffer::new()).await?;
        // The newest one comes first, and is the file itself. Microsoft does not hand out its content here.
        let found = list(&answer, "value")?.iter().skip(1);
        Ok(found.filter_map(|item| version(item, "id", "lastModifiedDateTime")).collect())
    }

    async fn onedrive_file(&self, file: &str) -> Result<String> {
        let url = self.onedrive_address(file, "?$select=id")?;
        let answer = self.ask(Request::get(url.as_str()), Buffer::new()).await?;
        answer["id"].as_str().map(str::to_owned).ok_or_else(nonsense)
    }

    async fn of_google(&self, file: &str) -> Result<Vec<Version>> {
        let now = self.google_file(file).await?;
        let (id, now) = (now["id"].as_str().ok_or_else(nonsense)?, now["headRevisionId"].as_str());
        let (mut versions, mut next) = (Vec::new(), None::<String>);
        for _ in 0..PAGES {
            let mut query = vec![("pageSize", "1000"), ("fields", "nextPageToken,revisions(id,size,modifiedTime)")];
            query.extend(next.as_deref().map(|next| ("pageToken", next)));
            let url = address(GOOGLE, &[id, "revisions"], &query)?;
            let answer = self.ask(Request::get(url.as_str()), Buffer::new()).await?;
            let found = list(&answer, "revisions")?.iter().filter_map(|item| version(item, "id", "modifiedTime"));
            versions.extend(found.filter(|version| now != Some(version.id.as_str())));
            next = answer["nextPageToken"].as_str().map(str::to_owned);
            if next.is_none() {
                break;
            }
        }
        Ok(versions)
    }

    /// Google knows files by a number, and a name can be there twice. The one that changed last counts, as everywhere
    /// else.
    pub async fn google_file(&self, file: &str) -> Result<Value> {
        self.google_item(&self.names(file), false).await
    }

    pub async fn google_item(&self, names: &[&str], folder: bool) -> Result<Value> {
        let mut found = json!({ "id": "root" });
        for (place, name) in names.iter().enumerate() {
            let id = found["id"].as_str().ok_or_else(nonsense)?;
            let is = if folder || place + 1 < names.len() { "=" } else { "!=" };
            let query = format!("{} and mimeType {is} '{FOLDER}'", called(name, id));
            let query = [
                ("q", query.as_str()),
                ("orderBy", "modifiedTime desc,createdTime desc"),
                ("pageSize", "1"),
                ("fields", "files(id,mimeType,headRevisionId,size,modifiedTime)"),
                ("supportsAllDrives", "true"),
                ("includeItemsFromAllDrives", "true"),
            ];
            let url = address(GOOGLE, &[], &query)?;
            let answer = self.ask(Request::get(url.as_str()), Buffer::new()).await?;
            found = list(&answer, "files")?.first().ok_or(Error::Absent)?.clone();
        }
        Ok(found)
    }

    /// The place at the end of the list of everything that has happened.
    pub async fn latest(&self) -> Result<String> {
        let answer = match self.provider {
            Provider::Dropbox => return self.dropbox_cursor().await,
            Provider::GoogleDrive => {
                let url = address(GOOGLE_NEWS, &["startPageToken"], &[("supportsAllDrives", "true")])?;
                self.ask(Request::get(url.as_str()), Buffer::new()).await?["startPageToken"].take()
            }
            _ => {
                let url = address(ONEDRIVE, &["root", "delta"], &[("token", "latest"), ("$select", "id")])?;
                self.ask(Request::get(url.as_str()), Buffer::new()).await?["@odata.deltaLink"].take()
            }
        };
        answer.as_str().map(str::to_owned).ok_or_else(nonsense)
    }

    /// What has happened since then, or nothing. Afterwards, `place` is at the end again.
    pub async fn since(&self, place: &mut String, pause: Duration) -> Result<Option<Heard>> {
        if self.provider == Provider::Dropbox {
            return self.dropbox_news(place).await;
        }
        tokio::time::sleep(pause).await;
        let (google, mut something) = (self.provider == Provider::GoogleDrive, false);
        loop {
            let url = if google {
                let fields = "nextPageToken,newStartPageToken,changes(fileId)";
                let query = [
                    ("pageToken", place.as_str()),
                    ("pageSize", "1000"),
                    ("fields", fields),
                    ("supportsAllDrives", "true"),
                    ("includeItemsFromAllDrives", "true"),
                ];
                address(GOOGLE_NEWS, &[], &query)?.to_string()
            } else {
                // The key goes there.
                if !place.starts_with("https://graph.microsoft.com/") {
                    return Err(nonsense());
                }
                place.clone()
            };
            let answer = self.ask(Request::get(url), Buffer::new()).await?;
            let (news, more, end) = if google {
                ("changes", "nextPageToken", "newStartPageToken")
            } else {
                ("value", "@odata.nextLink", "@odata.deltaLink")
            };
            something |= answer[news].as_array().is_some_and(|news| !news.is_empty());
            let next = answer[more].as_str();
            *place = next.or_else(|| answer[end].as_str()).ok_or_else(nonsense)?.to_owned();
            if next.is_none() {
                return Ok(something.then_some(Heard::Somewhere));
            }
        }
    }

    pub fn names<'a>(&'a self, file: &'a str) -> Vec<&'a str> {
        self.folder.split('/').chain(file.split('/')).filter(|name| !name.is_empty()).collect()
    }

    /// The same with another way to the server.
    pub fn with(&self, extra: Extra) -> Self {
        Self { transport: self.transport.with(extra), ..self.clone() }
    }

    pub async fn ask(&self, request: Builder, question: Buffer) -> Result<Value> {
        self.ask_with(request.header(header::AUTHORIZATION, format!("Bearer {LATER}")).body(question)).await
    }

    /// Without adding a key.
    pub async fn ask_with(&self, request: http::Result<Request<Buffer>>) -> Result<Value> {
        let answer = self.fetch(request).await?.into_body().to_buffer().await?;
        serde_json::from_slice(&answer.to_bytes()).map_err(|_| nonsense())
    }

    pub async fn send(&self, request: Builder, body: Buffer) -> Result<Response<HttpBody>> {
        self.fetch(request.header(header::AUTHORIZATION, format!("Bearer {LATER}")).body(body)).await
    }

    pub async fn fetch(&self, request: http::Result<Request<Buffer>>) -> Result<Response<HttpBody>> {
        let request = request.map_err(|error| Error::Here(error.to_string()))?;
        let answer = self.transport.fetch(request).await?;
        // Google says with this redirect to nowhere that it waits for the next piece of a big file.
        if answer.status().is_success() || answer.status() == StatusCode::PERMANENT_REDIRECT {
            return Ok(answer);
        }
        Err(match answer.status() {
            StatusCode::NOT_FOUND => Error::Absent,
            // Only the address for the pieces of a big file ends at some time.
            StatusCode::GONE => interrupted(),
            StatusCode::FORBIDDEN => Error::Refused("no permission".to_owned()),
            // The file is shorter than it was.
            StatusCode::RANGE_NOT_SATISFIABLE if self.provider == Provider::Dropbox => Error::Changed,
            StatusCode::RANGE_NOT_SATISFIABLE => interrupted(),
            StatusCode::PRECONDITION_FAILED => Error::Changed,
            StatusCode::LOCKED => Error::Locked(String::new()),
            StatusCode::INSUFFICIENT_STORAGE => Error::Full,
            StatusCode::CONFLICT if self.provider != Provider::Dropbox => Error::Changed,
            StatusCode::CONFLICT => dropbox::problem(&answer.into_body().to_buffer().await?.to_bytes()),
            status if status.is_client_error() && status != StatusCode::TOO_MANY_REQUESTS => {
                Error::Refused(format!("the server answers with {status}"))
            }
            status => Error::Unreachable(format!("the server answers with {status}")),
        })
    }
}

/// `size` is what was asked for. The connection itself notices if it ends too early.
pub fn pieces(content: HttpBody, size: Option<u64>) -> Pieces {
    let pieces = stream::try_unfold((content, size), |(mut content, left)| async move {
        if left == Some(0) {
            return Ok(None);
        }
        let mut piece = content.read().await?.to_bytes();
        if piece.is_empty() {
            // The file ends before the part that was asked for, so it is not the one that somebody saw.
            return if left.is_some() { Err(Error::Changed) } else { Ok(None) };
        }
        let left = left.map(|left| {
            piece.truncate(usize::try_from(left).unwrap_or(usize::MAX));
            left - piece.len() as u64
        });
        Ok(Some((piece, (content, left))))
    });
    pieces.boxed()
}

/// The service has lost the pieces of a big file, or has other ones. This says nothing about the file itself.
pub fn interrupted() -> Error {
    Error::Unreachable("the upload was interrupted".to_owned())
}

pub fn nonsense() -> Error {
    Error::Unreachable("the answer makes no sense".to_owned())
}

pub fn address(top: &str, names: &[&str], query: &[(&str, &str)]) -> Result<Url> {
    let mut url = Url::parse(top).map_err(|_| nonsense())?;
    // A name such as `..` would be left out, and the question would be another one.
    if names.iter().any(|name| matches!(*name, "" | "." | "..")) {
        return Err(nonsense());
    }
    url.path_segments_mut().map_err(|()| nonsense())?.extend(names);
    if !query.is_empty() {
        url.query_pairs_mut().extend_pairs(query);
    }
    Ok(url)
}

/// The question for everything with this name in a folder of Google.
pub fn called(name: &str, folder: &str) -> String {
    let name = name.replace('\\', r"\\").replace('\'', r"\'");
    format!("name = '{name}' and '{folder}' in parents and trashed = false")
}

pub fn list<'a>(answer: &'a Value, name: &str) -> Result<&'a Vec<Value>> {
    answer[name].as_array().ok_or_else(nonsense)
}

/// Nothing for something without a size, such as a document of Google.
fn version(item: &Value, id: &str, modified: &str) -> Option<Version> {
    let size = number(&item["size"])?;
    Some(Version { id: item[id].as_str()?.to_owned(), size, modified: time(&item[modified]) })
}

/// Google writes numbers as text.
pub fn number(value: &Value) -> Option<u64> {
    value.as_u64().or_else(|| value.as_str()?.parse().ok())
}

pub fn time(text: &Value) -> Option<SystemTime> {
    Some(text.as_str()?.parse::<Timestamp>().ok()?.into())
}
