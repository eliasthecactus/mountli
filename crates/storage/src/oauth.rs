//! Signing in with a service that has a page of its own for it, and the keys that come out of that.
//!
//! Such a service hands out two keys. One opens the files and is good for about an hour. The other one is good for
//! months, and only buys new ones of the first kind. Microsoft replaces that second key each time as well, so whoever
//! stores it has to hear about it.

use std::{
    fmt,
    sync::Arc,
    time::{Duration, SystemTime},
};

use serde::Deserialize;
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::Mutex;
use url::{Url, form_urlencoded};

use crate::{Error, PATIENCE, Provider, Result, Secrets, Speed, Target, http};

/// A key is replaced a little before its time, so that it does not end in the middle of a transfer.
const EARLY: Duration = Duration::from_secs(5 * 60);

/// One service, as its documentation describes it.
#[derive(Clone, Debug)]
pub struct Service {
    /// The page for the person.
    pub page: String,
    /// Where keys are handed out.
    pub keys: String,
    /// What Mountli asks for, and not more: to read and write files.
    pub scope: &'static str,
    more: &'static [(&'static str, &'static str)],
    /// Where the browser comes back to, without the port.
    host: &'static str,
    end: &'static str,
    /// 0 stands for any free one.
    pub port: u16,
    /// The name under which Mountli is registered there. Empty until somebody has done that.
    pub client: String,
    pub secret: String,
    /// An imitation of the whole service, for tests.
    pub files: Option<String>,
}

/// The names that the build brings, for example `MOUNTLI_DROPBOX_CLIENT=… cargo build`.
macro_rules! built_in {
    ($name:literal) => {
        option_env!($name).unwrap_or_default().to_owned()
    };
}

impl Service {
    /// `None` for everything that wants a password.
    pub fn of(provider: Provider) -> Option<Self> {
        Some(match provider {
            // The address has to be the registered one, letter for letter and with the same port.
            Provider::Dropbox => Self {
                page: "https://www.dropbox.com/oauth2/authorize".to_owned(),
                keys: "https://api.dropboxapi.com/oauth2/token".to_owned(),
                scope: "files.metadata.read files.content.read files.content.write",
                more: &[("token_access_type", "offline")],
                host: "localhost",
                end: "/",
                port: 28717,
                client: built_in!("MOUNTLI_DROPBOX_CLIENT"),
                secret: String::new(),
                files: None,
            },
            // Any port is fine. Without `consent`, a second login brings no lasting key.
            Provider::GoogleDrive => Self {
                page: "https://accounts.google.com/o/oauth2/v2/auth".to_owned(),
                keys: "https://oauth2.googleapis.com/token".to_owned(),
                scope: "https://www.googleapis.com/auth/drive",
                more: &[("access_type", "offline"), ("prompt", "consent")],
                host: "127.0.0.1",
                end: "/",
                port: 0,
                client: built_in!("MOUNTLI_GOOGLE_CLIENT"),
                // Google wants it from programs as well, and says itself that it is no secret there.
                secret: built_in!("MOUNTLI_GOOGLE_SECRET"),
                files: None,
            },
            // Any port is fine, but only for `localhost`, and the rest has to be as it was registered.
            Provider::OneDrive => Self {
                page: "https://login.microsoftonline.com/common/oauth2/v2.0/authorize".to_owned(),
                keys: "https://login.microsoftonline.com/common/oauth2/v2.0/token".to_owned(),
                scope: "offline_access Files.ReadWrite",
                more: &[("response_mode", "query"), ("prompt", "select_account")],
                host: "localhost",
                end: "",
                port: 0,
                client: built_in!("MOUNTLI_MICROSOFT_CLIENT"),
                secret: String::new(),
                files: None,
            },
            _ => return None,
        })
    }

    /// What this location needs of it. A library of SharePoint belongs to others as well, which is more to ask for.
    pub fn for_target(mut self, target: &Target) -> Self {
        if target.provider == Provider::OneDrive && !target.get("site").is_empty() {
            self.scope = "offline_access Files.ReadWrite.All Sites.Read.All";
        }
        self
    }
}

/// What the browser brings back.
#[derive(Debug, PartialEq, Eq)]
pub enum Heard {
    /// It does not belong to this login. Everybody on this computer can knock here.
    Nothing,
    /// The person said no.
    Declined,
    /// The service itself is not content. Only its short name for the reason.
    Refused(String),
    /// Good for one trade.
    Code(String),
}

/// One login, from the page to the keys.
pub struct Attempt {
    service: Service,
    client: String,
    secret: String,
    /// Only whoever started this login can finish it: the page gets the checksum, and the trade needs the original.
    verifier: String,
    state: String,
    back: String,
}

impl Attempt {
    /// `port` is where somebody listens by now.
    pub fn new(service: Service, client: &str, secret: &str, port: u16) -> Result<Self> {
        let back = format!("http://{}:{port}{}", service.host, service.end);
        let (client, secret) = (client.to_owned(), secret.to_owned());
        Ok(Self { service, client, secret, verifier: random()?, state: random()?, back })
    }

    /// The page to open.
    pub fn address(&self) -> Result<String> {
        let mut page = Url::parse(&self.service.page).map_err(|error| Error::Address(error.to_string()))?;
        page.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.client)
            .append_pair("redirect_uri", &self.back)
            .append_pair("scope", self.service.scope)
            .append_pair("state", &self.state)
            .append_pair("code_challenge", &url_safe(&Sha256::digest(&self.verifier)))
            .append_pair("code_challenge_method", "S256")
            .extend_pairs(self.service.more);
        Ok(page.into())
    }

    /// Looks at what somebody asked for, such as `/?code=…&state=…`.
    pub fn hear(&self, asked: &str) -> Heard {
        let Ok(asked) = Url::parse("http://127.0.0.1").and_then(|here| here.join(asked)) else { return Heard::Nothing };
        let find = |name: &str| asked.query_pairs().find(|(each, _)| each == name).map(|(_, value)| value.into_owned());
        let known = find("state").is_some_and(|state| state.as_bytes().ct_eq(self.state.as_bytes()).into());
        if asked.path() != "/" || !known {
            return Heard::Nothing;
        }
        match (find("error"), find("code")) {
            (Some(error), _) if error == "access_denied" => Heard::Declined,
            (Some(error), _) => Heard::Refused(plain(&error)),
            (None, Some(code)) if !code.is_empty() => Heard::Code(code),
            _ => Heard::Nothing,
        }
    }

    /// Trades the code for the lasting key. What comes back belongs into the vault.
    pub async fn trade(&self, code: &str) -> Result<Secrets> {
        let form = [
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &self.back),
            ("code_verifier", &self.verifier),
            ("client_id", &self.client),
        ];
        let keys = match ask(&http::careful()?, &self.service.keys, &form, &self.secret).await {
            // Nobody has to sign in again because of this, the name of the program is wrong.
            Err(Error::Login) => {
                let why = "the service does not accept the client ID, or it wants the secret that belongs to it";
                return Err(Error::Address(why.to_owned()));
            }
            keys => keys?,
        };
        let Some(refresh) = keys.refresh_token.filter(|key| !key.is_empty()) else {
            return Err(Error::Refused("the service gave no lasting permission".to_owned()));
        };
        let mut secrets = Secrets::default();
        secrets.0.insert("refresh".to_owned(), refresh);
        if !self.secret.is_empty() {
            secrets.0.insert("client".to_owned(), self.secret.clone());
        }
        Ok(secrets)
    }
}

/// Where the lasting key of a login is stored. More than one storage can use the same login, and then each of them has
/// to start with what the others have left.
pub trait Keeper: Send + Sync {
    fn latest(&self) -> Option<String>;
    /// Puts a new one in the place of the old one. Answers whether it is stored now.
    fn replace(&self, old: &str, new: &str) -> bool;
}

/// What a storage gets from outside, for example if its login can change while it is used.
#[derive(Clone, Default)]
pub struct Access {
    pub keeper: Option<Arc<dyn Keeper>>,
    /// Instead of the real one, for tests.
    pub service: Option<Service>,
    /// For all storages together.
    pub speed: Speed,
}

/// The keys of one storage.
pub struct Tokens {
    service: Service,
    client: String,
    secret: String,
    keeper: Option<Arc<dyn Keeper>>,
    http: reqwest::Client,
    now: Mutex<Now>,
}

struct Now {
    lasting: String,
    /// The last one that is known to be stored.
    stored: String,
    key: String,
    /// The clock on the wall, because the other one stops while a computer sleeps.
    until: SystemTime,
}

impl fmt::Debug for Tokens {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Tokens")
    }
}

/// Where the three services have their files.
const OWN: [&str; 3] = ["dropboxapi.com", "googleapis.com", "graph.microsoft.com"];

impl Tokens {
    pub fn new(target: &Target, secrets: &Secrets, access: &Access) -> Result<Arc<Self>> {
        let service = access.service.clone().or_else(|| Service::of(target.provider));
        let service = service.ok_or_else(|| Error::Address("this service has no page for a login".to_owned()))?;
        let lasting = match secrets.get("refresh") {
            "" => return Err(Error::Address("nobody has signed in yet".to_owned())),
            lasting => lasting.to_owned(),
        };
        Ok(Arc::new(Self {
            service,
            client: target.need("client")?.to_owned(),
            secret: secrets.get("client").to_owned(),
            keeper: access.keeper.clone(),
            http: http::careful()?,
            now: Mutex::new(Now {
                stored: lasting.clone(),
                lasting,
                key: String::new(),
                until: SystemTime::UNIX_EPOCH,
            }),
        }))
    }

    /// Nobody else gets the key, whatever an answer of the service says.
    pub fn belong_to(url: &Url) -> bool {
        let own = |host: &str| {
            OWN.iter().any(|own| host.strip_suffix(own).is_some_and(|rest| rest.is_empty() || rest.ends_with('.')))
        };
        url.scheme() == "https" && url.host_str().is_some_and(own)
    }

    /// Where the files really are. Only a test has something else here.
    pub fn aim(&self, url: Url) -> Url {
        let Some(files) = &self.service.files else { return url };
        let (path, query) = (url.path(), url.query().map(|query| format!("?{query}")).unwrap_or_default());
        Url::parse(&format!("{files}{path}{query}")).unwrap_or(url)
    }

    /// A key that works now. `refused` is the one that the service has just sent back.
    pub async fn key(self: &Arc<Self>, refused: Option<&str>) -> Result<String> {
        {
            let now = self.now.lock().await;
            if now.until > SystemTime::now() && refused != Some(&now.key) {
                return Ok(now.key.clone());
            }
        }
        // Whoever waits for this may give up at any time. The new lasting key must arrive anyway.
        let (tokens, refused) = (self.clone(), refused.map(str::to_owned));
        let renewed = tokio::spawn(async move { tokens.renew(refused.as_deref()).await }).await;
        renewed.unwrap_or_else(|_| Err(Error::Unreachable("the login was interrupted".to_owned())))
    }

    async fn renew(&self, refused: Option<&str>) -> Result<String> {
        let mut now = self.now.lock().await;
        if now.until > SystemTime::now() && refused != Some(&now.key) {
            return Ok(now.key.clone());
        }
        if let Some(latest) = self.keeper.as_ref().and_then(|keeper| keeper.latest()).filter(|key| !key.is_empty()) {
            // If nobody else was there, ours may be newer, because it could not be stored.
            if latest != now.stored {
                now.lasting.clone_from(&latest);
            }
            now.stored = latest;
        }
        let form = [("grant_type", "refresh_token"), ("refresh_token", &now.lasting), ("client_id", &self.client)];
        let keys = ask(&self.http, &self.service.keys, &form, &self.secret).await?;
        if let Some(lasting) = keys.refresh_token.filter(|key| !key.is_empty()) {
            now.lasting = lasting;
        }
        if now.lasting != now.stored {
            match &self.keeper {
                Some(keeper) if keeper.replace(&now.stored, &now.lasting) => now.stored = now.lasting.clone(),
                // The old one usually works for some weeks, and the next one gets its chance in an hour.
                _ => tracing::warn!("a new key for a login could not be stored"),
            }
        }
        let good = Duration::from_secs(keys.expires_in.unwrap_or(3600));
        now.key = keys.access_token;
        now.until = SystemTime::now() + good.saturating_sub(EARLY.min(good / 2));
        Ok(now.key.clone())
    }
}

#[derive(Deserialize)]
struct Keys {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
    #[serde(default)]
    refresh_token: Option<String>,
}

#[derive(Default, Deserialize)]
struct No {
    #[serde(default)]
    error: String,
}

/// No error from here ever contains what was sent or what came back.
async fn ask(http: &reqwest::Client, address: &str, form: &[(&str, &str)], secret: &str) -> Result<Keys> {
    // A program that nobody gave a secret must not send an empty one either.
    let secret = Some(("client_secret", secret)).filter(|(_, secret)| !secret.is_empty());
    let body = form_urlencoded::Serializer::new(String::new()).extend_pairs(form).extend_pairs(secret).finish();
    let request = http
        .post(address)
        .header(::http::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(::http::header::ACCEPT, "application/json")
        .timeout(PATIENCE)
        .body(body);
    let (status, body) = http::small(request).await?;
    if status.is_success() {
        let broken = |_| Error::Unreachable("the service gave an answer that makes no sense".to_owned());
        return serde_json::from_slice(&body).map_err(broken);
    }
    if status.is_server_error() || status.as_u16() == 429 {
        return Err(Error::Unreachable(format!("the service answered with {}", status.as_u16())));
    }
    let no: No = serde_json::from_slice(&body).unwrap_or_default();
    Err(match no.error.as_str() {
        "temporarily_unavailable" | "" => Error::Unreachable("the service cannot do this right now".to_owned()),
        _ => Error::Login,
    })
}

/// Whatever somebody else wrote is only repeated if it is a short name.
fn plain(text: &str) -> String {
    let good = text.len() <= 40 && text.bytes().all(|byte| byte.is_ascii_lowercase() || byte == b'_');
    if good { text.to_owned() } else { "it gives no reason".to_owned() }
}

/// 256 bits that nobody can guess, as text that may stand in an address.
fn random() -> Result<String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|error| Error::Here(error.to_string()))?;
    Ok(url_safe(&bytes))
}

fn url_safe(bytes: &[u8]) -> String {
    http::base64(bytes).trim_end_matches('=').replace('+', "-").replace('/', "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_only_goes_to_the_service_itself() {
        for (address, own) in [
            ("https://www.googleapis.com/upload/drive/v3/files/a?upload_id=1", true),
            ("https://content.dropboxapi.com/2/files/download", true),
            ("https://graph.microsoft.com/v1.0/me/drive", true),
            ("http://www.googleapis.com/", false),
            ("https://googleapis.com.evil.example/", false),
            ("https://evilgoogleapis.com/", false),
            ("https://evil.example/www.googleapis.com", false),
            ("https://192.168.1.1/", false),
        ] {
            assert_eq!(Tokens::belong_to(&Url::parse(address).unwrap()), own, "{address}");
        }
    }

    /// The documentation tells people to register exactly these addresses.
    #[test]
    fn every_page_is_safe_and_leads_back_to_this_computer() {
        for (provider, port, back) in [
            (Provider::Dropbox, 28717, "http://localhost:28717/"),
            (Provider::GoogleDrive, 0, "http://127.0.0.1:50123/"),
            (Provider::OneDrive, 0, "http://localhost:50123"),
        ] {
            let service = Service::of(provider).unwrap();
            assert_eq!(service.port, port);
            let port = if port == 0 { 50123 } else { port };
            let attempt = Attempt::new(service.clone(), "me", "", port).unwrap();
            let page = Url::parse(&attempt.address().unwrap()).unwrap();
            let find = |name: &str| page.query_pairs().find(|(each, _)| each == name).unwrap().1.into_owned();
            assert_eq!((page.scheme(), find("client_id").as_str()), ("https", "me"));
            assert_eq!((find("redirect_uri").as_str(), find("scope").as_str()), (back, service.scope));
            assert_eq!(find("code_challenge_method"), "S256");
            assert!(service.keys.starts_with("https://") && service.files.is_none());
            assert!(!page.as_str().contains(&attempt.verifier), "only the checksum leaves this computer");
        }
        assert!(Service::of(Provider::WebDav).is_none());
    }

    #[test]
    fn only_the_right_answer_counts() {
        let attempt = Attempt::new(Service::of(Provider::GoogleDrive).unwrap(), "me", "", 1).unwrap();
        let state = &attempt.state;
        let hear = |asked: &str| attempt.hear(&asked.replace("STATE", state));
        assert_eq!(hear("/?code=a%2Fb&state=STATE"), Heard::Code("a/b".to_owned()));
        assert_eq!(hear("/?error=access_denied&state=STATE"), Heard::Declined);
        assert_eq!(hear("/?error=server_error&state=STATE"), Heard::Refused("server_error".to_owned()));
        // What somebody else wrote is not repeated.
        let long = hear("/?error=%3Cscript%3E&state=STATE");
        assert_eq!(long, Heard::Refused("it gives no reason".to_owned()));
        for wrong in ["/", "/?code=a", "/?code=a&state=", "/?code=a&state=STATEx", "/x?code=a&state=STATE", "//", "x:y"]
        {
            assert_eq!(hear(wrong), Heard::Nothing, "{wrong}");
        }
        assert_eq!(hear("/?code=&state=STATE"), Heard::Nothing);
    }
}
