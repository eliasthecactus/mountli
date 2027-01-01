//! What a WebDAV server knows about a file or a folder, apart from what OpenDAL asks.

use std::fmt;

use http::{Method, StatusCode, header};
use url::Url;

use crate::{Error, PATIENCE, Result, Space, http as way};

#[derive(Clone)]
pub struct Properties {
    http: reqwest::Client,
    /// The folder of the location.
    files: Url,
    user: String,
    password: String,
}

impl fmt::Debug for Properties {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Properties")
    }
}

impl Properties {
    pub fn new(address: &str, folder: &str, user: &str, password: &str) -> Result<Self> {
        let mut files = Url::parse(address).map_err(|_| Error::Address("this is not an address".to_owned()))?;
        extend(&mut files, folder)?;
        Ok(Self { http: way::careful()?, files, user: user.to_owned(), password: password.to_owned() })
    }

    pub fn user(&self) -> &str {
        &self.user
    }

    pub fn password(&self) -> &str {
        &self.password
    }

    /// The start of a Nextcloud, with a `/` at the end.
    pub fn top(&self) -> Option<Url> {
        let (top, _) = self.files.path().split_once("/remote.php")?;
        let mut url = self.files.clone();
        url.set_path(&format!("{top}/"));
        Some(url)
    }

    /// A `/` at the end stands for a folder.
    pub fn address(&self, file: &str) -> Result<Url> {
        let mut url = self.files.clone();
        extend(&mut url, file)?;
        if file.is_empty() || file.ends_with('/') {
            // Without the slash at the end of a folder, some servers only answer with the address that has it.
            url.set_path(&format!("{}/", url.path().trim_end_matches('/')));
        }
        Ok(url)
    }

    /// A question or a wish about a file, with the login.
    pub fn request(&self, method: Method, file: &str) -> Result<reqwest::RequestBuilder> {
        Ok(self.to(method, self.address(file)?))
    }

    /// Only for addresses of this server.
    pub fn to(&self, method: Method, url: Url) -> reqwest::RequestBuilder {
        let request = self.without_login(method, url);
        if self.user.is_empty() { request } else { request.basic_auth(&self.user, Some(&self.password)) }
    }

    pub fn without_login(&self, method: Method, url: Url) -> reqwest::RequestBuilder {
        self.http.request(method, url)
    }

    /// `wanted` are the names of the properties, as XML.
    pub fn question(&self, file: &str, wanted: &str, depth: &str) -> Result<reqwest::RequestBuilder> {
        let question = format!(
            r#"<?xml version="1.0"?><d:propfind xmlns:d="DAV:" xmlns:oc="http://owncloud.org/ns" xmlns:nc="http://nextcloud.org/ns"><d:prop>{wanted}</d:prop></d:propfind>"#
        );
        let request = self.request(method("PROPFIND")?, file)?.timeout(PATIENCE).header("Depth", depth);
        Ok(request.header(header::CONTENT_TYPE, "application/xml").body(question))
    }

    async fn ask(&self, file: &str, wanted: &str) -> Result<String> {
        let (status, body) = way::small(self.question(file, wanted, "0")?).await?;
        match status {
            StatusCode::MULTI_STATUS => Ok(String::from_utf8_lossy(&body).into_owned()),
            StatusCode::NOT_FOUND => Err(Error::Absent),
            StatusCode::UNAUTHORIZED => Err(Error::Login),
            status => Err(Error::Refused(format!("the server answers with {status}"))),
        }
    }

    /// Nextcloud and ownCloud give every file a number that stays the same when it moves.
    pub async fn number(&self, file: &str) -> Result<Option<String>> {
        let answer = self.ask(file, "<oc:fileid/>").await?;
        Ok(digits(&answer, "fileid").map(str::to_owned))
    }

    /// The mark of the folder of the location.
    pub async fn mark(&self) -> Result<String> {
        let answer = self.ask("", "<d:getetag/>").await?;
        let mark = answer.split_once("getetag>").and_then(|(_, rest)| Some(rest.split_once('<')?.0.to_owned()));
        mark.ok_or_else(|| Error::Refused("the folder has no mark".to_owned()))
    }

    pub async fn space(&self) -> Result<Option<Space>> {
        Ok(space(&self.ask("", "<d:quota-available-bytes/><d:quota-used-bytes/>").await?))
    }
}

/// One that only WebDAV knows.
pub fn method(name: &str) -> Result<Method> {
    Method::from_bytes(name.as_bytes()).map_err(|error| Error::Here(error.to_string()))
}

/// Without a limit, a Nextcloud answers with a negative number.
fn space(answer: &str) -> Option<Space> {
    let number = |name| digits(answer, name)?.parse::<u64>().ok();
    let free = number("quota-available-bytes")?;
    Some(Space { free, total: free.saturating_add(number("quota-used-bytes")?) })
}

/// Nothing else in the answer is of interest, so it is not worth reading all of it.
fn digits<'a>(answer: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = answer.split_once(&format!("{name}>"))?;
    let (number, _) = rest.split_once('<')?;
    let number = number.trim();
    (!number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())).then_some(number)
}

pub(crate) fn extend(url: &mut Url, path: &str) -> Result<()> {
    let mut segments = url.path_segments_mut().map_err(|()| Error::Address("this is not an address".to_owned()))?;
    segments.pop_if_empty().extend(path.split('/').filter(|name| !name.is_empty()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use mountli_testserver::password;

    use super::*;

    #[test]
    fn only_a_number_is_a_number() {
        assert_eq!(digits("<d:prop><oc:fileid>4711</oc:fileid></d:prop>", "fileid"), Some("4711"));
        for wrong in ["<oc:fileid/>", "<oc:fileid></oc:fileid>", "<oc:fileid>../7</oc:fileid>", ""] {
            assert_eq!(digits(wrong, "fileid"), None, "{wrong}");
        }
    }

    #[test]
    fn a_folder_without_a_limit_says_nothing() {
        let answer = |free: &str| {
            let free = format!("<d:quota-available-bytes>{free}</d:quota-available-bytes>");
            space(&format!("<d:prop>{free}<d:quota-used-bytes>30</d:quota-used-bytes></d:prop>"))
        };
        assert_eq!(answer("70"), Some(Space { free: 70, total: 100 }));
        assert_eq!(answer("0"), Some(Space { free: 0, total: 30 }));
        assert_eq!(answer("-3"), None);
        assert_eq!(space("<d:prop><d:quota-available-bytes/><d:quota-used-bytes/></d:prop>"), None);
    }

    #[test]
    fn names_stay_names_in_an_address() {
        let properties =
            Properties::new("https://example.ch/remote.php/dav/files/anna/", "/Work/", "", &password()).unwrap();
        let mut url = properties.files;
        assert!(url.path().ends_with("/anna/Work"), "{url}");
        extend(&mut url, "/A & B/100%.txt").unwrap();
        assert!(url.path().ends_with("/Work/A%20&%20B/100%25.txt"), "{url}");
    }
}
