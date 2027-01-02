//! Keeps other web pages out. A page from anywhere can send requests to this computer, and a name that an attacker
//! controls can point here, so neither the address nor the rules of the browser are enough.

use std::sync::Arc;

use axum::{
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
    media-src 'self'; font-src 'self'; connect-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'; \
    frame-ancestors 'none'";

/// Under which name this server may be reached.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Site {
    /// Only on this computer.
    Local,
    /// Under one public address, such as `https://files.example.ch`. No other one is answered.
    Public { origin: Arc<str>, host: Arc<str> },
}

fn local(authority: &str) -> bool {
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

impl Site {
    /// Takes the address as a person types it. Without `https`, everybody in between could read the files.
    pub fn public(address: &str) -> Result<Self, String> {
        let wrong = || format!("{address:?} is not an address such as https://files.example.ch.");
        let host = address.trim().trim_end_matches('/').strip_prefix("https://").ok_or_else(wrong)?.to_lowercase();
        let host = host.strip_suffix(":443").unwrap_or(&host);
        let plain = |sign: char| sign.is_ascii_alphanumeric() || ".-:[]".contains(sign);
        if host.is_empty() || host.starts_with(':') || !host.chars().all(plain) {
            return Err(wrong());
        }
        Ok(Self::Public { origin: format!("https://{host}").into(), host: host.into() })
    }

    /// With a port in the address, something else probably answers under the same name, and possibly without HTTPS. The
    /// rule for HTTPS would count for that as well.
    fn has_a_name_of_its_own(&self) -> bool {
        matches!(self, Self::Public { host, .. } if !host.trim_end_matches(|sign: char| sign.is_ascii_digit()).ends_with(':'))
    }

    fn allows(&self, headers: &HeaderMap) -> bool {
        let text = |name| headers.get(name).map(|value| value.to_str().unwrap_or("?"));
        let (origin, host) = (text(header::ORIGIN), text(header::HOST));
        match self {
            Self::Local => {
                origin.is_none_or(|origin| origin.strip_prefix("http://").is_some_and(local)) && host.is_some_and(local)
            }
            Self::Public { origin: own, host: name } => {
                let named = |host: &str| host.strip_suffix(":443").unwrap_or(host).eq_ignore_ascii_case(name);
                origin.is_none_or(|origin| *origin == **own) && host.is_some_and(named)
            }
        }
    }
}

pub async fn protect(State(site): State<Site>, request: Request, next: Next) -> Response {
    let mut answer = if site.allows(request.headers()) {
        next.run(request).await
    } else {
        (StatusCode::FORBIDDEN, "Mountli does not answer under this address. See --address.\n").into_response()
    };
    let headers = answer.headers_mut();
    // A file from a storage brings a stricter rule of its own.
    headers.entry(header::CONTENT_SECURITY_POLICY).or_insert(HeaderValue::from_static(POLICY));
    headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert("cross-origin-resource-policy", HeaderValue::from_static("same-origin"));
    if site.has_a_name_of_its_own() {
        // From now on, the browser never tries it without encryption, where somebody in between could answer.
        headers.insert(header::STRICT_TRANSPORT_SECURITY, HeaderValue::from_static("max-age=31536000"));
    }
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(site: &Site, host: &str, origin: Option<&str>) -> bool {
        let mut headers = HeaderMap::new();
        headers.insert(header::HOST, host.parse().unwrap());
        if let Some(origin) = origin {
            headers.insert(header::ORIGIN, origin.parse().unwrap());
        }
        site.allows(&headers)
    }

    #[test]
    fn other_pages_and_other_names_are_refused() {
        let check = |host, origin| check(&Site::Local, host, origin);
        assert!(check("127.0.0.1:8717", None));
        assert!(check("localhost:1420", Some("http://localhost:1420")));
        assert!(check("[::1]:8717", Some("http://[::1]:8717")));
        assert!(!check("127.0.0.1:8717", Some("https://evil.example")));
        assert!(!check("127.0.0.1:8717", Some("http://127.0.0.1.evil.example")));
        assert!(!check("127.0.0.1:8717", Some("null")));
        assert!(!check("evil.example:8717", None));
        assert!(!Site::Local.allows(&HeaderMap::new()));
    }

    #[test]
    fn a_public_address_is_the_only_one() {
        let site = Site::public("https://Files.Example.ch/").unwrap();
        assert!(check(&site, "files.example.ch", None));
        assert!(check(&site, "files.example.ch:443", Some("https://files.example.ch")));
        for (host, origin) in [
            ("127.0.0.1:8717", None),
            ("files.example.ch:8717", None),
            ("files.example.ch.evil.example", None),
            ("files.example.ch", Some("http://files.example.ch")),
            ("files.example.ch", Some("https://evil.example")),
            ("files.example.ch", Some("null")),
        ] {
            assert!(!check(&site, host, origin), "{host} {origin:?}");
        }
        assert!(check(
            &Site::public("https://nas.local:8443").unwrap(),
            "nas.local:8443",
            Some("https://nas.local:8443")
        ));
        for (address, alone) in [
            ("https://files.example.ch", true),
            ("https://files.example.ch:443", true),
            ("https://nas.local:8443", false),
            ("https://[2001:db8::1]", true),
            ("https://[2001:db8::1]:8443", false),
        ] {
            assert_eq!(Site::public(address).unwrap().has_a_name_of_its_own(), alone, "{address}");
        }
        assert!(!Site::Local.has_a_name_of_its_own());
        for wrong in
            ["http://files.example.ch", "files.example.ch", "https://", "https://a/b", "https://a@b", "https://:1"]
        {
            assert!(Site::public(wrong).is_err(), "{wrong}");
        }
    }
}
