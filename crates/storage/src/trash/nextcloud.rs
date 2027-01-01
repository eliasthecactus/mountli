//! The trash of a Nextcloud, over WebDAV, in the way that its documentation describes.
//!
//! What the documentation does not say was tried out. Without the folder around it, Nextcloud puts something at the top
//! of the account, which can be outside of the location. If the name is taken, it takes another one. And it says that
//! everything went well even if nothing came back. So Mountli looks before and after.

use std::{
    fmt,
    time::{Duration, UNIX_EPOCH},
};

use futures_util::TryStreamExt;
use http::{StatusCode, header};
use percent_encoding::percent_decode_str;
use quick_xml::{
    Error as Broken, Reader,
    escape::resolve_xml_entity,
    events::{BytesRef, Event},
};
use tokio::io::{AsyncBufRead, AsyncReadExt, BufReader};
use tokio_util::io::StreamReader;
use url::Url;

use super::{Back, SHOWN, Trash, Trashed, fits, join, known_as};
use crate::{
    Error, PATIENCE, Result,
    drive::nonsense,
    http::{BUSY, DIGESTION, lost},
    properties::{Properties, extend, method},
    versions::account,
};

/// The names of the properties, as XML.
const WANTED: &str = "<d:resourcetype/><d:getcontentlength/><oc:size/><oc:fileid/><nc:trashbin-filename/>\
                      <nc:trashbin-original-location/><nc:trashbin-deletion-time/>";
const NUMBER: &str = "<d:resourcetype/><oc:fileid/>";
/// A trash with a hundred thousand files is shorter than this.
const LONGEST: u64 = 256 << 20;

#[derive(Clone)]
pub struct Bin {
    files: Properties,
    /// The folder of this account, with the trash and the place for what comes back.
    top: Url,
    /// The folder of the location, from the top of the account.
    folder: Vec<String>,
}

impl fmt::Debug for Bin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Bin")
    }
}

/// One file or folder in an answer.
#[derive(Debug, Default, PartialEq, Eq)]
struct Found {
    href: String,
    folder: bool,
    length: String,
    size: String,
    number: String,
    name: String,
    location: String,
    deleted: String,
}

impl Found {
    fn slot(&mut self, name: &str) -> Option<&mut String> {
        Some(match name {
            "href" => &mut self.href,
            "getcontentlength" => &mut self.length,
            "size" => &mut self.size,
            "fileid" => &mut self.number,
            "trashbin-filename" => &mut self.name,
            "trashbin-original-location" => &mut self.location,
            "trashbin-deletion-time" => &mut self.deleted,
            _ => return None,
        })
    }

    /// The last name in its address.
    fn id(&self) -> Result<String> {
        let id = self.href.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        percent_decode_str(id).decode_utf8().map(Into::into).map_err(|_| nonsense())
    }
}

/// The items in an answer, one after the other. An answer that ends too early is an error, and never a shorter list.
struct Answer<R> {
    reader: Reader<R>,
    piece: Vec<u8>,
    begun: bool,
    complete: bool,
}

impl<R: AsyncBufRead + Unpin> Answer<R> {
    fn new(content: R) -> Self {
        let mut reader = Reader::from_reader(content);
        reader.config_mut().expand_empty_elements = true;
        Self { reader, piece: Vec::new(), begun: false, complete: false }
    }

    async fn next(&mut self) -> Result<Option<Found>> {
        let mut found: Option<Found> = None;
        let mut text = None::<String>;
        loop {
            self.piece.clear();
            let event = self.reader.read_event_into_async(&mut self.piece).await.map_err(|error| match error {
                Broken::Io(_) => Error::Unreachable("the connection failed".to_owned()),
                _ => nonsense(),
            })?;
            match event {
                Event::Start(tag) => match tag.local_name().into_inner() {
                    "multistatus" if !self.begun => self.begun = true,
                    _ if !self.begun || self.complete => return Err(nonsense()),
                    "response" => found = Some(Found::default()),
                    "collection" => found.iter_mut().for_each(|found| found.folder = true),
                    _ => text = Some(String::new()),
                },
                Event::Text(piece) => {
                    if let Some(text) = &mut text {
                        text.push_str(&piece);
                    }
                }
                Event::CData(piece) => {
                    if let Some(text) = &mut text {
                        text.push_str(&piece);
                    }
                }
                Event::GeneralRef(sign) => {
                    if let Some(text) = &mut text {
                        spell(&sign, text)?;
                    }
                }
                Event::End(tag) => match tag.local_name().into_inner() {
                    "multistatus" => self.complete = true,
                    "response" => return Ok(found),
                    name => {
                        // What a file does not have comes as well, and is empty.
                        if let (Some(found), Some(text)) = (&mut found, text.take().filter(|text| !text.is_empty()))
                            && let Some(slot) = found.slot(name)
                        {
                            *slot = text;
                        }
                    }
                },
                Event::Eof if self.complete => return Ok(None),
                Event::Eof => return Err(nonsense()),
                _ => {}
            }
        }
    }
}

/// A letter that is written as a number or as a word.
fn spell(sign: &BytesRef<'_>, text: &mut String) -> Result<()> {
    if let Some(letter) = sign.resolve_char_ref().map_err(|_| nonsense())? {
        text.push(letter);
    } else {
        text.push_str(resolve_xml_entity(sign).ok_or_else(nonsense)?);
    }
    Ok(())
}

impl Bin {
    /// Nothing if this is not the address of a Nextcloud. `folder` is the one that the location shows, from there.
    pub fn new(address: &str, folder: &str, files: &Properties) -> Result<Option<Self>> {
        let Some((server, account, rest)) = account(address) else { return Ok(None) };
        let mut top = Url::parse(server).map_err(|_| Error::Address("this is not an address".to_owned()))?;
        extend(&mut top, &format!("remote.php/dav/trashbin/{account}"))?;
        let rest = rest.split('/').map(|name| percent_decode_str(name).decode_utf8_lossy().into_owned());
        let folder = rest.chain(folder.split('/').map(str::to_owned)).filter(|name| !name.is_empty()).collect();
        Ok(Some(Self { files: files.clone(), top, folder }))
    }

    fn address(&self, part: &str, id: Option<&str>) -> Result<Url> {
        let mut url = self.top.clone();
        extend(&mut url, part)?;
        if let Some(id) = id {
            url.path_segments_mut().map_err(|()| nonsense())?.push(id);
        }
        Ok(url)
    }

    async fn ask(&self, url: Url, depth: &str, wanted: &str) -> Result<Answer<impl AsyncBufRead + Unpin + use<>>> {
        let question = format!(
            r#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns" xmlns:nc="http://nextcloud.org/ns"><d:prop>{wanted}</d:prop></d:propfind>"#
        );
        let request = self.files.to(method("PROPFIND")?, url).header("Depth", depth);
        let request = request.header(header::CONTENT_TYPE, "application/xml").body(question);
        // A long trash takes a while before the first word.
        let answer = tokio::time::timeout(BUSY, request.send()).await.map_err(|_| silent())?.map_err(lost)?;
        match answer.status() {
            StatusCode::MULTI_STATUS => {}
            status => return Err(refused(status)),
        }
        let pieces = Box::pin(answer.bytes_stream().map_err(std::io::Error::other));
        // Nothing for this long means that the server is gone.
        let pieces = futures_util::stream::try_unfold(pieces, |mut pieces| async move {
            match tokio::time::timeout(PATIENCE, pieces.try_next()).await {
                Ok(piece) => Ok(piece?.map(|piece| (piece, pieces))),
                Err(_) => Err(std::io::Error::from(std::io::ErrorKind::TimedOut)),
            }
        });
        Ok(Answer::new(BufReader::new(StreamReader::new(Box::pin(pieces)).take(LONGEST))))
    }

    /// One single file or folder.
    async fn about(&self, url: Url, wanted: &str) -> Result<Found> {
        self.ask(url, "0", wanted).await?.next().await?.ok_or_else(nonsense)
    }

    pub async fn list(&self) -> Result<Trash> {
        let mut answer = match self.ask(self.address("trash", None)?, "1", WANTED).await {
            // Without the app "Deleted files" there is nothing at this address. But that is also what somebody hears
            // whose own folder is gone.
            Err(Error::Absent) => {
                self.about(self.files.address("")?, NUMBER).await?;
                return Err(Error::NoTrash);
            }
            answer => answer?,
        };
        let (mut items, mut more, mut whole) = (Vec::new(), false, false);
        while let Some(found) = answer.next().await? {
            // Only the trash itself has no old place. Anything else like that would be something unknown.
            if found.name.is_empty() && found.location.is_empty() && found.folder && !whole {
                whole = true;
                continue;
            }
            items.extend(self.item(&found)?);
            if items.len() > 2 * SHOWN {
                let newest = Trash::new(items, more);
                (items, more) = (newest.items, newest.more);
            }
        }
        if whole { Ok(Trash::new(items, more)) } else { Err(nonsense()) }
    }

    /// Nothing for something that was not in the folder of this location.
    fn item(&self, found: &Found) -> Result<Option<Trashed>> {
        let way: Vec<_> = found.location.split('/').filter(|name| !matches!(*name, "" | ".")).collect();
        let Some((_, above)) = way.split_last().filter(|_| !way.contains(&"..") && fits(&found.name)) else {
            return Err(nonsense());
        };
        let here = above.len() >= self.folder.len() && above.iter().zip(&self.folder).all(|(one, other)| one == other);
        let Some(name) = known_as(&found.name).filter(|_| here) else { return Ok(None) };
        let inside = &above[self.folder.len()..];
        let size = if found.size.is_empty() { &found.length } else { &found.size };
        Ok(Some(Trashed {
            id: found.id()?,
            name: name.to_owned(),
            place: format!("/{}", inside.join("/")),
            folder: found.folder,
            size: size.parse().ok(),
            deleted: found.deleted.parse().ok().map(|seconds| UNIX_EPOCH + Duration::from_secs(seconds)),
        }))
    }

    pub async fn recover(&self, id: &str) -> Result<Back> {
        if !fits(id) {
            return Err(Error::Absent);
        }
        let found = self.about(self.address("trash", Some(id))?, WANTED).await?;
        // What was somewhere else is not shown, so it does not come back from here either.
        let item = self.item(&found)?.ok_or(Error::Absent)?;
        match self.about(self.files.address(&item.place)?, NUMBER).await {
            Ok(around) if around.folder => {}
            Ok(_) | Err(Error::Absent) => return Err(Error::NoFolder),
            Err(error) => return Err(error),
        }
        let back = |name: &str| Back {
            place: item.place.clone(),
            name: name.to_owned(),
            wanted: item.name.clone(),
            folder: item.folder,
        };
        let old = self.files.address(&join(&item.place, &found.name))?;
        let taken = match self.about(old.clone(), NUMBER).await {
            Ok(_) => true,
            Err(Error::Absent) => false,
            Err(error) => return Err(error),
        };
        self.put_back(id).await?;
        if !taken && self.about(old, NUMBER).await.is_ok_and(|now| now.folder == item.folder) {
            return Ok(back(&found.name));
        }
        // It has got another name, and only the number tells which one.
        let mut around = self.ask(self.files.address(&item.place)?, "1", NUMBER).await?;
        while let Some(now) = around.next().await? {
            if !found.number.is_empty() && now.number == found.number {
                return Ok(back(&now.id()?));
            }
        }
        match self.about(self.address("trash", Some(id))?, WANTED).await {
            Ok(_) => Err(Error::Refused("the server did not put it back".to_owned())),
            // Somebody else has done something with it or with the folder around it at this very moment.
            Err(Error::Absent) => Err(Error::Changed),
            Err(error) => Err(error),
        }
    }

    async fn put_back(&self, id: &str) -> Result<()> {
        let to = self.address("restore", Some(id))?;
        let request =
            self.files.to(method("MOVE")?, self.address("trash", Some(id))?).header("Destination", to.as_str());
        // A folder with a lot in it takes its time.
        let answer = request.timeout(DIGESTION).send().await.map_err(lost)?;
        if answer.status().is_success() { Ok(()) } else { Err(refused(answer.status())) }
    }
}

fn silent() -> Error {
    Error::Unreachable("the server does not answer".to_owned())
}

fn refused(status: StatusCode) -> Error {
    match status {
        StatusCode::NOT_FOUND => Error::Absent,
        StatusCode::UNAUTHORIZED => Error::Login,
        StatusCode::INSUFFICIENT_STORAGE => Error::Full,
        status if status.is_client_error() && status != StatusCode::TOO_MANY_REQUESTS => {
            Error::Refused(format!("the server answers with {status}"))
        }
        status => Error::Unreachable(format!("the server answers with {status}")),
    }
}
