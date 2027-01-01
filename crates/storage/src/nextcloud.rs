//! Signing in with a Nextcloud through its own page, which its makers call "Login Flow v2".
//!
//! Mountli asks the server for a page, a person confirms there, and the server hands out a password that is only for
//! Mountli. The browser never has to come back, so this works on every device.

use http::{StatusCode, header};
use reqwest::Client;
use serde::Deserialize;
use url::Url;

use crate::{Error, PATIENCE, Result, http as way};

/// How Nextcloud names the password in the settings of the account.
const NAME: &str = if cfg!(target_os = "macos") {
    "Mountli (Mac)"
} else if cfg!(target_os = "windows") {
    "Mountli (Windows)"
} else if cfg!(target_os = "ios") {
    "Mountli (iPhone)"
} else if cfg!(target_os = "android") {
    "Mountli (Android)"
} else {
    "Mountli (Linux)"
};
const START: &str = "index.php/login/v2";
/// People copy the address from their browser, with the page that they are on.
const PAGES: [&str; 6] = ["/index.php", "/remote.php", "/apps/", "/login", "/settings/", "/s/"];

/// A login that waits for a person.
pub struct Visit {
    http: Client,
    /// The top of the Nextcloud, with a `/` at the end.
    top: Url,
    page: Url,
    poll: Url,
    token: String,
}

/// What a person has allowed.
pub struct Allowed {
    /// The address of the files.
    pub address: String,
    pub user: String,
    pub password: String,
}

#[derive(Deserialize)]
struct Started {
    poll: Poll,
    login: String,
}

#[derive(Deserialize)]
struct Poll {
    token: String,
    endpoint: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Granted {
    login_name: String,
    app_password: String,
}

impl Visit {
    /// `typed` is what a person knows as the address of their Nextcloud.
    pub async fn start(typed: &str) -> Result<Self> {
        let http = way::careful()?;
        let typed = top(typed)?;
        let mut asked = typed.join(START).map_err(wrong)?;
        for _ in 0..3 {
            let request = http.post(asked.clone()).header(header::USER_AGENT, NAME).timeout(PATIENCE);
            let answer = request.send().await.map_err(way::lost)?;
            // Usually from `http` to `https`.
            if answer.status().is_redirection() {
                let to = answer.headers().get(header::LOCATION).and_then(|to| to.to_str().ok()).unwrap_or_default();
                asked = same_server(&asked, asked.join(to).map_err(wrong)?)?;
                continue;
            }
            let found = answer.status() == StatusCode::OK;
            let started = way::read(answer).await.ok().filter(|_| found);
            let started: Option<Started> = started.and_then(|body| serde_json::from_slice(&body).ok());
            let Some(Started { poll, login }) = started else {
                let why = "there is no Nextcloud at this address, or it does not offer a login in the browser";
                return Err(Error::Address(why.to_owned()));
            };
            let top = top(asked.as_str())?;
            let page = same_server(&top, Url::parse(&login).map_err(wrong)?)?;
            let endpoint = same_server(&top, Url::parse(&poll.endpoint).map_err(wrong)?)?;
            return Ok(Self { http, top, page, poll: endpoint, token: poll.token });
        }
        Err(Error::Address("the server sends everybody around in circles".to_owned()))
    }

    /// The page to open.
    pub fn address(&self) -> &str {
        self.page.as_str()
    }

    /// Whether somebody has confirmed it by now. The server hands the password out only once.
    pub async fn ask(&self) -> Result<Option<Allowed>> {
        let body = url::form_urlencoded::Serializer::new(String::new()).append_pair("token", &self.token).finish();
        let request = self
            .http
            .post(self.poll.clone())
            .header(header::USER_AGENT, NAME)
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .timeout(PATIENCE)
            .body(body);
        let (status, body) = way::small(request).await?;
        if status != StatusCode::OK {
            return match status {
                StatusCode::NOT_FOUND => Ok(None),
                status => Err(Error::Unreachable(format!("the server answered with {}", status.as_u16()))),
            };
        }
        let granted: Granted = serde_json::from_slice(&body)
            .map_err(|_| Error::Unreachable("the server gave an answer that makes no sense".to_owned()))?;
        let (user, password) = (granted.login_name, granted.app_password);
        let id = self.id(&user, &password).await.unwrap_or_else(|| user.clone());
        let mut address = self.top.join("remote.php/dav/files").map_err(wrong)?;
        if let Ok(mut path) = address.path_segments_mut() {
            path.push(&id);
        }
        Ok(Some(Allowed { address: address.into(), user, password }))
    }

    /// The folder with the files carries the name of the account, and people can also sign in with an e-mail address.
    async fn id(&self, user: &str, password: &str) -> Option<String> {
        let address = self.top.join("ocs/v2.php/cloud/user?format=json").ok()?;
        let (status, body) = way::small(signed(self.http.get(address), user, password)).await.ok()?;
        let about: serde_json::Value = serde_json::from_slice(&body).ok().filter(|_| status == StatusCode::OK)?;
        about["ocs"]["data"]["id"].as_str().filter(|id| !id.is_empty() && !matches!(*id, "." | "..")).map(str::to_owned)
    }
}

impl Allowed {
    /// Makes the password useless, because nobody wants it after all.
    pub async fn give_back(&self) -> Result<()> {
        let address = top(&self.address)?.join("ocs/v2.php/core/apppassword").map_err(wrong)?;
        way::small(signed(way::careful()?.delete(address), &self.user, &self.password)).await.map(drop)
    }
}

fn signed(request: reqwest::RequestBuilder, user: &str, password: &str) -> reqwest::RequestBuilder {
    request
        .basic_auth(user, Some(password))
        .header(header::USER_AGENT, NAME)
        .header("OCS-APIRequest", "true")
        .timeout(PATIENCE)
}

fn wrong(_: url::ParseError) -> Error {
    Error::Address("this is not the address of a server".to_owned())
}

/// The top of the Nextcloud in an address that somebody typed or copied.
fn top(typed: &str) -> Result<Url> {
    let typed = typed.trim();
    let full = if typed.contains("://") { typed.to_owned() } else { format!("https://{typed}") };
    let mut url = Url::parse(&full).map_err(wrong)?;
    if !matches!(url.scheme(), "https" | "http") || !url.has_host() {
        return Err(wrong(url::ParseError::EmptyHost));
    }
    let path = url.path();
    let end = PAGES.iter().filter_map(|page| path.find(page)).min().unwrap_or(path.len());
    let path = format!("{}/", path[..end].trim_end_matches('/'));
    url.set_path(&path);
    url.set_query(None);
    url.set_fragment(None);
    let _ = url.set_username("");
    let _ = url.set_password(None);
    Ok(url)
}

/// The address, if it leads to the same server. Nobody types their password on a page that belongs to somebody else.
///
/// Behind a proxy, a Nextcloud often believes that it speaks `http`. Then the way that is known to be safe stays.
fn same_server(known: &Url, mut given: Url) -> Result<Url> {
    let elsewhere = || Error::Address("the server wants to send you to another server for the login".to_owned());
    if given.host_str() != known.host_str() || !given.username().is_empty() || given.password().is_some() {
        return Err(elsewhere());
    }
    let port = given.port_or_known_default();
    match (known.scheme(), given.scheme()) {
        (one, other) if one == other && port == known.port_or_known_default() => Ok(given),
        ("http", "https") if known.port().is_none() && given.port().is_none() => Ok(given),
        ("https", "http") if given.port().is_none() || given.port() == known.port() => {
            given.set_scheme("https").map_err(|()| elsewhere())?;
            given.set_port(known.port()).map_err(|()| elsewhere())?;
            Ok(given)
        }
        _ => Err(elsewhere()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_may_come_from_the_browser() {
        for (typed, expected) in [
            ("cloud.example.ch", "https://cloud.example.ch/"),
            (" https://cloud.example.ch/ ", "https://cloud.example.ch/"),
            ("http://nas:8080/nextcloud", "http://nas:8080/nextcloud/"),
            ("https://example.ch/cloud/index.php/apps/files/?dir=/", "https://example.ch/cloud/"),
            ("https://cloud.example.ch/apps/dashboard/", "https://cloud.example.ch/"),
            ("https://cloud.example.ch/remote.php/dav/files/anna", "https://cloud.example.ch/"),
            ("https://anna@cloud.example.ch/login#x", "https://cloud.example.ch/"),
        ] {
            assert_eq!(top(typed).unwrap().as_str(), expected);
        }
        for typed in ["", "https://", "file:///etc", "ftp://cloud.example.ch", "javascript://x/%0aalert(1)"] {
            assert!(top(typed).is_err(), "{typed}");
        }
    }

    #[test]
    fn nobody_is_sent_to_another_server() {
        let check = |known: &str, given: &str| {
            same_server(&Url::parse(known).unwrap(), Url::parse(given).unwrap()).map(String::from).ok()
        };
        let good = |known, given, expected: &str| assert_eq!(check(known, given).as_deref(), Some(expected), "{given}");
        good("https://a.ch/", "https://a.ch/login", "https://a.ch/login");
        good("https://a.ch/", "https://A.ch:443/login", "https://a.ch/login");
        good("http://a.ch/", "https://a.ch/login", "https://a.ch/login");
        good("http://a.ch:81/", "http://a.ch:81/login", "http://a.ch:81/login");
        // What was typed as safe stays safe.
        good("https://a.ch/", "http://a.ch/login", "https://a.ch/login");
        good("https://a.ch:444/", "http://a.ch:444/login", "https://a.ch:444/login");
        for (known, given) in [
            ("https://a.ch/", "https://b.ch/login"),
            ("https://a.ch/", "https://a.ch.b.ch/login"),
            ("https://a.ch/", "https://a.ch@b.ch/login"),
            ("https://a.ch/", "https://b.ch@a.ch/login"),
            ("https://a.ch/", "https://a.ch:8443/login"),
            ("http://a.ch/", "http://a.ch:81/login"),
            ("http://a.ch:81/", "https://a.ch/login"),
            ("https://a.ch/", "file://a.ch/etc"),
            ("https://a.ch/", "javascript:alert(1)"),
        ] {
            assert_eq!(check(known, given), None, "{given}");
        }
    }
}
