//! Keeps other web pages out. A page from anywhere can send requests to this computer, and a name that an attacker
//! controls can point here, so neither the address nor the rules of the browser are enough.

use axum::{
    extract::Request,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    middleware::Next,
    response::{IntoResponse, Response},
};

const POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' data:; \
    font-src 'self'; connect-src 'self'; manifest-src 'self'; base-uri 'none'; form-action 'none'; \
    frame-ancestors 'none'";

fn local(authority: &str) -> bool {
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or_default(),
        None => authority.split(':').next().unwrap_or_default(),
    };
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

fn allowed(headers: &HeaderMap) -> bool {
    let text = |name| headers.get(name).map(|value| value.to_str().unwrap_or("?"));
    let origin = text(header::ORIGIN).is_none_or(|origin| origin.strip_prefix("http://").is_some_and(local));
    origin && text(header::HOST).is_some_and(local)
}

pub async fn protect(request: Request, next: Next) -> Response {
    let mut answer =
        if allowed(request.headers()) { next.run(request).await } else { StatusCode::FORBIDDEN.into_response() };
    let headers = answer.headers_mut();
    for (name, value) in [
        (header::CONTENT_SECURITY_POLICY, POLICY),
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
    ] {
        headers.insert(name, HeaderValue::from_static(value));
    }
    headers.entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static("no-store"));
    answer
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_pages_and_other_names_are_refused() {
        let check = |host: &str, origin: Option<&str>| {
            let mut headers = HeaderMap::new();
            headers.insert(header::HOST, host.parse().unwrap());
            if let Some(origin) = origin {
                headers.insert(header::ORIGIN, origin.parse().unwrap());
            }
            allowed(&headers)
        };
        assert!(check("127.0.0.1:8717", None));
        assert!(check("localhost:1420", Some("http://localhost:1420")));
        assert!(check("[::1]:8717", Some("http://[::1]:8717")));
        assert!(!check("127.0.0.1:8717", Some("https://evil.example")));
        assert!(!check("127.0.0.1:8717", Some("http://127.0.0.1.evil.example")));
        assert!(!check("127.0.0.1:8717", Some("null")));
        assert!(!check("evil.example:8717", None));
        assert!(!allowed(&HeaderMap::new()));
    }
}
