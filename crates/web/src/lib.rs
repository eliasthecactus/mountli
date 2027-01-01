//! The web client: the same interface and the same engine, in a browser.
//!
//! For now it only talks to the computer it runs on. Whoever wants in needs the secret from the address that
//! `mountli serve` prints. The page trades it for a cookie, and the secret disappears from the address bar.

mod guard;
mod pages;

use std::{io, net::Ipv4Addr, sync::Arc};

use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{HeaderMap, StatusCode, header},
    middleware,
    response::{IntoResponse, Response},
    routing::post,
};
use mountli_engine::{Engine, Error};
use serde::Deserialize;
use serde_json::Value;
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;

/// Everything a request needs to know.
#[derive(Clone)]
struct App {
    engine: Arc<Engine>,
    /// Printed once for the person who started the server.
    secret: Arc<str>,
    /// Lives in the browser after the secret was accepted.
    session: Arc<str>,
    /// Browsers send a cookie to every port of a computer, so the name keeps two servers apart.
    cookie: Arc<str>,
}

pub struct Server {
    listener: TcpListener,
    app: App,
    port: u16,
}

impl Server {
    /// Port 0 takes any free one.
    pub async fn bind(engine: Arc<Engine>, port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await?;
        let port = listener.local_addr()?.port();
        Ok(Self { listener, app: App::new(engine, port)?, port })
    }

    pub fn engine(&self) -> Arc<Engine> {
        self.app.engine.clone()
    }

    /// The address to open. What follows the `#` never leaves the browser, so it is in no log.
    pub fn address(&self) -> String {
        format!("http://127.0.0.1:{}/#{}", self.port, self.app.secret)
    }

    pub async fn run(self, stop: impl Future<Output = ()> + Send + 'static) -> io::Result<()> {
        axum::serve(self.listener, router(self.app)).with_graceful_shutdown(stop).await
    }
}

impl App {
    fn new(engine: Arc<Engine>, port: u16) -> io::Result<Self> {
        let cookie = format!("mountli-{port}").into();
        Ok(Self { engine, secret: random()?.into(), session: random()?.into(), cookie })
    }

    fn signed_in(&self, headers: &HeaderMap) -> bool {
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|line| line.to_str().ok())
            .flat_map(|line| line.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .any(|(name, value)| *name == *self.cookie && same(value, &self.session))
    }
}

fn random() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(io::Error::other)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// Takes the same time for a nearly right guess as for a wrong one.
fn same(a: &str, b: &str) -> bool {
    a.as_bytes().ct_eq(b.as_bytes()).into()
}

fn router(app: App) -> Router {
    Router::new()
        .route("/api/session", post(sign_in))
        .route("/api/call/{name}", post(call))
        .fallback(pages::serve)
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn(guard::protect))
        .with_state(app)
}

#[derive(Deserialize)]
struct SignIn {
    secret: String,
}

async fn sign_in(State(app): State<App>, Json(given): Json<SignIn>) -> Response {
    if !same(&given.secret, &app.secret) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let cookie = format!("{}={}; Path=/; HttpOnly; SameSite=Strict", app.cookie, app.session);
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, cookie)]).into_response()
}

async fn call(
    State(app): State<App>,
    Path(name): Path<String>,
    headers: HeaderMap,
    Json(params): Json<Value>,
) -> Response {
    if !app.signed_in(&headers) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let work = tokio::task::spawn_blocking(move || app.engine.call(&name, params));
    match work.await {
        Ok(Ok(value)) => Json(value).into_response(),
        Ok(Err(error)) => (status(&error), Json(error)).into_response(),
        Err(error) => {
            tracing::error!("a call ended early: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn status(error: &Error) -> StatusCode {
    match error {
        Error::UnknownCall(_) => StatusCode::NOT_FOUND,
        Error::Invalid { .. } => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    }
}

#[cfg(test)]
mod tests {
    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    use super::*;

    fn app() -> App {
        App::new(Arc::new(Engine::with_examples().unwrap()), 8717).unwrap()
    }

    fn request(path: &str, cookie: Option<String>, body: &str) -> Request<Body> {
        let mut request =
            Request::post(path).header(header::HOST, "127.0.0.1:8717").header(header::CONTENT_TYPE, "application/json");
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        request.body(Body::from(body.to_owned())).unwrap()
    }

    async fn send(app: &App, request: Request<Body>) -> Response {
        router(app.clone()).oneshot(request).await.unwrap()
    }

    #[tokio::test]
    async fn the_secret_opens_the_door_and_nothing_else_does() {
        let app = app();
        for wrong in ["", "0", &app.session.clone()] {
            let body = serde_json::json!({ "secret": wrong }).to_string();
            assert_eq!(send(&app, request("/api/session", None, &body)).await.status(), StatusCode::UNAUTHORIZED);
        }
        let body = serde_json::json!({ "secret": &*app.secret }).to_string();
        let answer = send(&app, request("/api/session", None, &body)).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
        let cookie = answer.headers()[header::SET_COOKIE].to_str().unwrap().to_owned();
        assert!(cookie.contains("HttpOnly") && cookie.contains("SameSite=Strict"));
        assert!(!cookie.contains(&*app.secret));

        let given = cookie.split(';').next().unwrap().to_owned();
        let answer = send(&app, request("/api/call/overview", Some(given), "{}")).await;
        assert_eq!(answer.status(), StatusCode::OK);
        let body = answer.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap()["examples"], true);
    }

    #[tokio::test]
    async fn no_call_works_without_a_session() {
        let app = app();
        let cookies = [
            None,
            Some(String::new()),
            Some("mountli-8717=".to_owned()),
            Some(format!("mountli-8717={}", app.secret)),
            Some(format!("mountli-1={}", app.session)),
        ];
        for cookie in cookies {
            let answer = send(&app, request("/api/call/overview", cookie, "{}")).await;
            assert_eq!(answer.status(), StatusCode::UNAUTHORIZED);
        }
    }

    #[tokio::test]
    async fn problems_have_a_fitting_status() {
        let app = app();
        let cookie = Some(format!("theme=1; mountli-8717={}", app.session));
        let status = async |path, body| send(&app, request(path, cookie.clone(), body)).await.status();
        assert_eq!(status("/api/call/nothing", "{}").await, StatusCode::NOT_FOUND);
        assert_eq!(status("/api/call/settings.set", "{}").await, StatusCode::BAD_REQUEST);
        assert_eq!(status("/api/call/overview", "{").await, StatusCode::BAD_REQUEST);
        assert_eq!(status("/api/call/overview", &"1".repeat(70_000)).await, StatusCode::PAYLOAD_TOO_LARGE);
    }
}
