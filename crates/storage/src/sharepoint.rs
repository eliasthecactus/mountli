//! A library of SharePoint, or the OneDrive that somebody has at work.
//!
//! Microsoft shows it in the same way as the OneDrive of the person who signed in, only under the number of the library.
//! So everything else speaks about the own OneDrive, and the address is changed right before a question leaves. People
//! know the address of their library from the browser, and Microsoft knows which number belongs to it.

use futures_util::{FutureExt, future::BoxFuture};
use http::Request;
use opendal::Buffer;
use percent_encoding::percent_decode_str;
use reqwest::Url;
use serde_json::Value;
use tokio::sync::OnceCell;

use crate::{
    Error, Provider, Result,
    drive::{Drive, address, list, nonsense},
    http::Transport,
};

/// The address of the own OneDrive, for everything that comes behind it.
const OWN: &str = "/v1.0/me/drive";
const SITES: &str = "https://graph.microsoft.com/v1.0/sites";
/// More than 200 libraries on one page is rare, and nobody has 2'000 of them.
const PAGES: usize = 10;
/// How many sites can be inside each other.
const DEEP: usize = 3;
/// What the browser shows behind a library or a site, and what is no folder in there.
const PAGES_OF_SHAREPOINT: [&str; 4] = ["Forms", "SitePages", "_layouts", "Lists"];

pub struct Library {
    host: String,
    /// The site, and the library if there is one. As people see it, without any signs for a browser.
    path: Vec<String>,
    /// How many parts of the path belong to the site, at least.
    site: usize,
    drive: OnceCell<String>,
}

impl Library {
    /// Takes what stands in the browser while somebody looks at the library.
    pub fn new(shown: &str) -> Result<Self> {
        let wrong = || Error::Address("this is not an address of SharePoint".to_owned());
        let shown = Url::parse(shown).map_err(|_| wrong())?;
        let host = shown.host_str().filter(|host| shown.scheme() == "https" && host.contains('.')).ok_or_else(wrong)?;
        let parts = shown.path_segments().into_iter().flatten().filter(|part| !part.is_empty());
        let mut path: Vec<_> = parts.map(|part| percent_decode_str(part).decode_utf8_lossy().into_owned()).collect();
        // `/:f:/r/sites/…` leads to the folder itself, and `/:f:/s/…` only to something that was shared.
        if path.first().is_some_and(|part| part.starts_with(':')) {
            if path.get(1).is_none_or(|part| part != "r") {
                let why = "this is a link for sharing. Open the library in the browser and take the address from there";
                return Err(Error::Address(why.to_owned()));
            }
            path.drain(..2);
        }
        if path.last().is_some_and(|last| last.to_lowercase().ends_with(".aspx")) {
            let page =
                path.iter().position(|part| PAGES_OF_SHAREPOINT.iter().any(|page| page.eq_ignore_ascii_case(part)));
            path.truncate(page.unwrap_or(path.len() - 1));
        }
        let inside = path
            .first()
            .is_some_and(|part| ["sites", "teams", "personal"].iter().any(|kind| kind.eq_ignore_ascii_case(part)));
        let site = if inside { 2 } else { 0 };
        if path.len() < site {
            return Err(wrong());
        }
        Ok(Self { host: host.to_owned(), path, site, drive: OnceCell::new() })
    }

    /// The same question, but for this library. Whatever does not ask for the own OneDrive stays as it is.
    pub fn aim<'a>(&'a self, url: Url, way: &'a Transport) -> BoxFuture<'a, Result<Url>> {
        async move {
            let Some(rest) = url.path().strip_prefix(OWN) else { return Ok(url) };
            let drive = self.drive.get_or_try_init(|| self.find(way)).await?;
            let path = format!("/v1.0/drives/{drive}{rest}");
            let mut url = url;
            url.set_path(&path);
            Ok(url)
        }
        .boxed()
    }

    async fn find(&self, way: &Transport) -> Result<String> {
        let drive = Drive::new(Provider::OneDrive, way.clone(), String::new());
        let ask = async |url: Url| match drive.ask(Request::get(url.as_str()), Buffer::new()).await {
            // Microsoft answers like this if the company does not exist, or if the account has no SharePoint at all.
            Err(Error::Refused(why)) if why.contains("400") => Err(Error::Absent),
            answer => answer,
        };
        // A site can be inside another one, and nothing in the address says where the library begins.
        for depth in self.site..=self.path.len().min(self.site + DEEP) {
            let (site, rest) = self.path.split_at(depth);
            let mut names = vec![self.host.clone()];
            if !site.is_empty() {
                names[0].push(':');
                names.extend_from_slice(site);
            }
            let names: Vec<_> = names.iter().map(String::as_str).collect();
            let found = match ask(address(SITES, &names, &[("$select", "id")])?).await {
                Err(Error::Absent) if depth > self.site => break,
                found => found?,
            };
            let site = text(&found["id"])?;
            if rest.is_empty() {
                return number(&ask(address(SITES, &[site, "drive"], &[("$select", "id")])?).await?);
            }
            let mut next = Some(address(SITES, &[site, "drives"], &[("$select", "id,webUrl")])?);
            let mut best: Option<(usize, String)> = None;
            for _ in 0..PAGES {
                let Some(url) = next.take() else { break };
                let answer = ask(url).await?;
                for library in list(&answer, "value")? {
                    if let Some(depth) = self.leads_to(&library["webUrl"])
                        && best.as_ref().is_none_or(|(known, _)| *known < depth)
                    {
                        best = Some((depth, number(library)?));
                    }
                }
                // The key goes there.
                let more = answer["@odata.nextLink"].as_str().filter(|more| more.starts_with(SITES));
                next = more.and_then(|more| Url::parse(more).ok());
            }
            if let Some((_, found)) = best {
                return Ok(found);
            }
        }
        Err(Error::Absent)
    }

    /// Whether the address of this location is the one of the library, or is inside it.
    fn leads_to(&self, library: &Value) -> Option<usize> {
        let library = Url::parse(library.as_str()?).ok()?;
        let parts: Vec<_> = library.path_segments()?.filter(|part| !part.is_empty()).collect();
        let same = parts
            .iter()
            .zip(&self.path)
            .all(|(part, own)| percent_decode_str(part).decode_utf8_lossy().to_lowercase() == own.to_lowercase());
        (same && parts.len() <= self.path.len()).then_some(parts.len())
    }
}

fn text(value: &Value) -> Result<&str> {
    value.as_str().filter(|text| !text.is_empty()).ok_or_else(nonsense)
}

/// It becomes a part of every address from now on.
fn number(library: &Value) -> Result<String> {
    let number = text(&library["id"])?;
    let good = number.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"!-_".contains(&byte));
    good.then(|| number.to_owned()).ok_or_else(nonsense)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_address_from_the_browser_is_enough() {
        let read = |address: &str| Library::new(address).map(|library| (library.path.join("/"), library.site));
        let team = Ok(("sites/Team/Shared Documents".to_owned(), 2));
        for address in [
            "https://contoso.sharepoint.com/sites/Team/Shared%20Documents",
            "https://contoso.sharepoint.com/sites/Team/Shared%20Documents/",
            "https://contoso.sharepoint.com/sites/Team/Shared%20Documents/Forms/AllItems.aspx?id=%2Fsites&viewid=1",
            "https://contoso.sharepoint.com/:f:/r/sites/Team/Shared%20Documents?csf=1&web=1",
        ] {
            assert_eq!(read(address), team, "{address}");
        }
        for (address, path, site) in [
            ("https://contoso.sharepoint.com/sites/Team", "sites/Team", 2),
            ("https://contoso.sharepoint.com/sites/Team/SitePages/Home.aspx", "sites/Team", 2),
            ("https://contoso.sharepoint.com/sites/Team/_layouts/15/viewlsts.aspx?view=14", "sites/Team", 2),
            ("https://contoso-my.sharepoint.com/personal/anna/_layouts/15/onedrive.aspx", "personal/anna", 2),
            ("https://contoso.sharepoint.com", "", 0),
            ("https://contoso.sharepoint.com/Documents", "Documents", 0),
        ] {
            assert_eq!(read(address), Ok((path.to_owned(), site)), "{address}");
        }
        for address in [
            "contoso",
            "http://contoso.sharepoint.com/sites/Team",
            "https://contoso.sharepoint.com/sites",
            "https://contoso.sharepoint.com/:f:/s/Team/Eabc",
        ] {
            assert!(matches!(read(address), Err(Error::Address(_))), "{address}");
        }
    }

    #[test]
    fn a_library_is_found_by_its_address() {
        let library = Library::new("https://contoso.sharepoint.com/sites/Team/Shared%20Documents/Plans").unwrap();
        let leads = |address: &str| library.leads_to(&Value::from(address));
        assert_eq!(leads("https://contoso.sharepoint.com/sites/team/Shared%20Documents"), Some(3));
        assert_eq!(leads("https://contoso.sharepoint.com/sites/Team/Shared"), None);
        assert_eq!(leads("https://contoso.sharepoint.com/sites/Team/Shared%20Documents/Plans/2026"), None);
    }
}
