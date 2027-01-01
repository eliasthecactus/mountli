//! Servers that say when somebody has changed something, and others that can be asked with one short question.

use std::{collections::BTreeSet, fmt, time::Duration};

use futures_util::{SinkExt, StreamExt};
use http::{Method, StatusCode, header};
use serde_json::Value;
use sha1::{Digest, Sha1};
use tokio::time::{sleep, timeout};
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{
        Message,
        protocol::{Role, WebSocketConfig},
    },
};
use url::Url;

use crate::{Error, PATIENCE, Result, UNFINISHED, drive::Drive, http as way, properties::Properties, smb::Ear};

/// A Nextcloud sends a sign of life every half a minute.
const SILENCE: Duration = Duration::from_secs(90);
/// A Nextcloud with many apps has much to say about itself.
const LONG: usize = 4 << 20;
/// What a server adds to the secret of a request, as the standard for these connections says.
const SALT: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Where something on the server is different now.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    /// In these folders. Some of them may be new.
    Folders(BTreeSet<String>),
    /// The server does not say where.
    Somewhere,
}

/// Hears about everything that happens after it was made.
pub struct Watch {
    way: Way,
    /// The names on the server are encrypted, so nobody outside understands them.
    hidden: bool,
}

enum Way {
    Share(Box<Ear>),
    Push(Box<WebSocketStream<reqwest::Upgraded>>),
    /// The mark of the folder at the top changes with everything in it.
    Top(Properties, String),
    /// The place in the long list of everything that has ever happened there.
    Drive(Drive, String),
}

impl fmt::Debug for Watch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self.way {
            Way::Share(_) => "Share",
            Way::Push(_) => "Push",
            Way::Top(..) => "Top",
            Way::Drive(..) => "Drive",
        })
    }
}

impl From<Ear> for Watch {
    fn from(ear: Ear) -> Self {
        Self { way: Way::Share(Box::new(ear)), hidden: false }
    }
}

impl Watch {
    pub(crate) async fn of_drive(drive: Drive) -> Result<Self> {
        let place = drive.latest().await?;
        Ok(Self { way: Way::Drive(drive, place), hidden: false })
    }

    /// Only for a Nextcloud and its relatives. With its push service, it tells everything at once.
    pub(crate) async fn of_cloud(server: Properties) -> Result<Self> {
        let way = match push(&server).await {
            Ok(Some(socket)) => Way::Push(Box::new(socket)),
            // Many have the service and no working way to it from outside.
            _ => {
                let mark = server.mark().await?;
                Way::Top(server, mark)
            }
        };
        Ok(Self { way, hidden: false })
    }

    pub(crate) fn hidden(self) -> Self {
        Self { hidden: true, ..self }
    }

    /// Whether it really hears everything. Samba only knows what happens through itself, and nothing about changes that
    /// other programs make on the server.
    pub fn complete(&self) -> bool {
        !matches!(self.way, Way::Share(_))
    }

    /// Whether it says in which folders something has changed.
    pub fn exact(&self) -> bool {
        !self.hidden
            && matches!(&self.way, Way::Share(_) | Way::Drive(Drive { provider: crate::Provider::Dropbox, .. }, _))
    }

    /// Waits until something has changed. `pause` is the time between two questions to a server that does not say
    /// anything by itself. After an error, a new one is needed.
    pub async fn next(&mut self, pause: Duration) -> Result<Heard> {
        let heard = match &mut self.way {
            Way::Share(ear) => ear.next().await?,
            Way::Push(socket) => pushed(socket).await?,
            Way::Top(server, mark) => loop {
                sleep(pause).await;
                let now = server.mark().await?;
                if now != *mark {
                    *mark = now;
                    break Heard::Somewhere;
                }
            },
            Way::Drive(drive, place) => loop {
                if let Some(heard) = drive.since(place, pause).await? {
                    break heard;
                }
            },
        };
        Ok(if self.hidden { Heard::Somewhere } else { heard })
    }
}

/// The folders around some paths, without what Mountli itself writes while an upload goes on.
pub fn folders<'a>(paths: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    let split = paths.into_iter().map(|path| path.trim_matches('/').rsplit_once('/').unwrap_or(("", path)));
    split.filter(|(_, name)| !name.starts_with(UNFINISHED)).map(|(folder, _)| format!("/{folder}")).collect()
}

/// The address of the push service. The password goes there, so it has to be the same server, and as safe as before.
fn endpoint(about: &Value, top: &Url) -> Option<Url> {
    let found = about.pointer("/ocs/data/capabilities/notify_push/endpoints/websocket")?.as_str()?;
    let mut url = Url::parse(found).ok()?;
    let safe = url.scheme() == "wss" || (url.scheme() == "ws" && top.scheme() == "http");
    if !safe || url.host() != top.host() {
        return None;
    }
    let scheme = if url.scheme() == "wss" { "https" } else { "http" };
    url.set_scheme(scheme).ok()?;
    Some(url)
}

async fn push(server: &Properties) -> Result<Option<WebSocketStream<reqwest::Upgraded>>> {
    let Some(top) = server.top() else { return Ok(None) };
    let wrong = |_| Error::Address("this is not an address".to_owned());
    let about = top.join("ocs/v2.php/cloud/capabilities?format=json").map_err(wrong)?;
    let request = server.to(Method::GET, about).timeout(PATIENCE).header("OCS-APIRequest", "true");
    let answer = request.header(header::ACCEPT, "application/json").send().await.map_err(way::lost)?;
    let about = serde_json::from_slice(&way::read_up_to(answer, LONG).await?).unwrap_or_default();
    let Some(endpoint) = endpoint(&about, &top) else { return Ok(None) };

    let mut secret = [0; 16];
    getrandom::fill(&mut secret).map_err(|error| Error::Here(error.to_string()))?;
    let secret = way::base64(&secret);
    let request = server.without_login(Method::GET, endpoint);
    let request = request.header(header::CONNECTION, "Upgrade").header(header::UPGRADE, "websocket");
    let request = request.header(header::SEC_WEBSOCKET_VERSION, "13").header(header::SEC_WEBSOCKET_KEY, &secret);
    let answer = timeout(PATIENCE, request.send()).await.map_err(|_| quiet())?.map_err(way::lost)?;
    let proof = way::base64(&Sha1::digest(format!("{secret}{SALT}")));
    let right =
        answer.headers().get(header::SEC_WEBSOCKET_ACCEPT).is_some_and(|given| given.as_bytes() == proof.as_bytes());
    if answer.status() != StatusCode::SWITCHING_PROTOCOLS || !right {
        return Ok(None);
    }
    let connection = answer.upgrade().await.map_err(way::lost)?;
    let limits = WebSocketConfig::default().max_message_size(Some(LONG)).max_frame_size(Some(LONG));
    let mut socket = WebSocketStream::from_raw_socket(connection, Role::Client, Some(limits)).await;
    for word in [server.user(), server.password()] {
        socket.send(Message::text(word)).await.map_err(|_| quiet())?;
    }
    let welcome = timeout(PATIENCE, async {
        while let Some(Ok(message)) = socket.next().await {
            if let Message::Text(text) = message {
                return text.as_str() == "authenticated";
            }
        }
        false
    });
    Ok(welcome.await.unwrap_or_default().then_some(socket))
}

async fn pushed(socket: &mut WebSocketStream<reqwest::Upgraded>) -> Result<Heard> {
    loop {
        let message = match timeout(SILENCE, socket.next()).await {
            Ok(message) => message,
            Err(_) => {
                // A router between here and there forgets a quiet connection, and nobody says so.
                socket.send(Message::Ping(Vec::new().into())).await.map_err(|_| quiet())?;
                timeout(PATIENCE, socket.next()).await.map_err(|_| quiet())?
            }
        };
        match message {
            Some(Ok(Message::Text(text))) if text.starts_with("notify_file") => return Ok(Heard::Somewhere),
            Some(Ok(Message::Close(_)) | Err(_)) | None => return Err(quiet()),
            Some(Ok(_)) => {}
        }
    }
}

fn quiet() -> Error {
    Error::Unreachable("the server stopped to say what changes".to_owned())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn the_password_goes_to_no_other_server() {
        let found = |top: &str, push: &str| {
            let about = json!({ "ocs": { "data": { "capabilities": { "notify_push": { "endpoints": { "websocket": push } } } } } });
            endpoint(&about, &Url::parse(top).unwrap()).map(|url| url.to_string())
        };
        let here = "https://cloud.example.ch/nextcloud/";
        assert_eq!(found(here, "wss://cloud.example.ch/push/ws").unwrap(), "https://cloud.example.ch/push/ws");
        assert_eq!(found("http://nas:8080/", "ws://nas:7867/ws").unwrap(), "http://nas:7867/ws");
        for wrong in
            ["ws://cloud.example.ch/push/ws", "wss://elsewhere.example/push/ws", "https://cloud.example.ch/ws", "x"]
        {
            assert_eq!(found(here, wrong), None, "{wrong}");
        }
        assert_eq!(endpoint(&json!({}), &Url::parse(here).unwrap()), None);
    }

    #[test]
    fn only_folders_are_named() {
        let paths = ["/Letter.txt", "Work/Plan.docx", "/Work/Deep/", "Work/.mountli-12", ".mountli-away-3/x"];
        assert_eq!(folders(paths), ["/", "/.mountli-away-3", "/Work"].map(str::to_owned).into());
    }
}
