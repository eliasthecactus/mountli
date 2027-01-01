//! The login of a Nextcloud in the browser, imitated. The files of the account are only for somebody who came this way.

use std::{collections::HashMap, sync::Arc};

use axum::{
    Router,
    extract::{Path, State, WebSocketUpgrade},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{delete, get, post},
};
use base64::{Engine, prelude::BASE64_STANDARD};
use serde_json::json;
use tokio::sync::broadcast;

use crate::{Control, invented, lock, word};

/// People can sign in with their address, but the folder carries the name of the account.
const USER: &str = "anna@example.ch";
const ID: &str = "anna";
pub const FILES: &str = "/remote.php/dav/files/anna";
pub const TRASH: &str = "/remote.php/dav/trashbin/anna";

#[derive(Default)]
pub struct Cloud {
    /// The token that Mountli asks with, for each token in the address of a page.
    waiting: HashMap<String, String>,
    allowed: HashMap<String, String>,
    passwords: Vec<String>,
    page: Option<String>,
    poll: Option<String>,
    /// Everybody who listens to the push service, if there is one.
    listeners: Option<broadcast::Sender<()>>,
}

impl Control {
    /// From now on, the page for the login or the address for the answer belongs to somebody else.
    pub fn lead_astray(&self, page: Option<&str>, poll: Option<&str>) {
        let mut cloud = lock(&self.cloud);
        (cloud.page, cloud.poll) = (page.map(str::to_owned), poll.map(str::to_owned));
    }

    /// What a person does on the page with this address.
    pub fn confirm(&self, page: &str) {
        confirm(self, page.rsplit('/').next().unwrap_or_default());
    }

    /// From now on, there is a push service, which says something with [`Control::push`].
    pub fn start_push(&self) {
        lock(&self.cloud).listeners = Some(broadcast::channel(16).0);
    }

    /// How many people hear it.
    pub fn push(&self) -> usize {
        lock(&self.cloud).listeners.as_ref().map_or(0, |listeners| listeners.send(()).unwrap_or_default())
    }

    /// Everybody loses the connection, and nobody gets a new one.
    pub fn end_push(&self) {
        lock(&self.cloud).listeners = None;
    }

    /// How many passwords for programs there are.
    pub fn passwords(&self) -> usize {
        lock(&self.cloud).passwords.len()
    }

    pub(crate) fn signed_in(&self, headers: &HeaderMap) -> bool {
        let given = headers.get(header::AUTHORIZATION).and_then(|value| value.to_str().ok()?.strip_prefix("Basic "));
        let given = given.and_then(|text| String::from_utf8(BASE64_STANDARD.decode(text).ok()?).ok());
        let given = given.as_deref().and_then(|text| text.split_once(':'));
        given.is_some_and(|(user, password)| user == USER && lock(&self.cloud).passwords.iter().any(|p| p == password))
    }
}

pub fn router() -> Router<Arc<Control>> {
    Router::new()
        .route("/index.php/login/v2", post(start))
        .route("/login/v2/flow/{token}", get(page).post(press))
        .route("/login/v2/poll", post(poll))
        .route("/ocs/v2.php/cloud/user", get(about))
        .route("/ocs/v2.php/cloud/capabilities", get(capabilities))
        .route("/push/ws", get(listen))
        .route("/ocs/v2.php/core/apppassword", delete(forget))
}

async fn start(State(control): State<Arc<Control>>, headers: HeaderMap) -> String {
    let host = headers.get(header::HOST).and_then(|host| host.to_str().ok()).unwrap_or_default();
    let here = format!("http://{host}");
    let (page, token) = (invented(), invented());
    let mut cloud = lock(&control.cloud);
    cloud.waiting.insert(page.clone(), token.clone());
    json!({
        "poll": { "token": token, "endpoint": format!("{}/login/v2/poll", cloud.poll.as_ref().unwrap_or(&here)) },
        "login": format!("{}/login/v2/flow/{page}", cloud.page.as_ref().unwrap_or(&here)),
    })
    .to_string()
}

async fn page() -> Html<&'static str> {
    Html("<!doctype html><title>Login</title><form method=post><button>Grant access</button></form>")
}

async fn press(State(control): State<Arc<Control>>, Path(page): Path<String>) -> Html<&'static str> {
    confirm(&control, &page);
    Html("<!doctype html><title>Login</title>Account connected")
}

fn confirm(control: &Control, page: &str) {
    let mut cloud = lock(&control.cloud);
    let Some(token) = cloud.waiting.remove(page) else { return };
    let password = invented();
    cloud.passwords.push(password.clone());
    cloud.allowed.insert(token, password);
    drop(cloud);
    let mut path = String::new();
    for folder in ["remote.php", "dav", "files", ID] {
        path = format!("{path}/{folder}");
        control.create_folder(&path);
    }
    control.write(&format!("{path}/Welcome.txt"), "Hello");
}

async fn poll(State(control): State<Arc<Control>>, body: String) -> Response {
    match lock(&control.cloud).allowed.remove(&word(&body, "token")) {
        Some(password) => {
            json!({ "server": "http://elsewhere.example", "loginName": USER, "appPassword": password }).to_string()
        }
        None => return (StatusCode::NOT_FOUND, "[]").into_response(),
    }
    .into_response()
}

async fn about(State(control): State<Arc<Control>>, headers: HeaderMap) -> Response {
    if !control.signed_in(&headers) || !headers.contains_key("ocs-apirequest") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    json!({ "ocs": { "data": { "id": ID, "email": USER } } }).to_string().into_response()
}

async fn capabilities(State(control): State<Arc<Control>>, headers: HeaderMap) -> Response {
    if !headers.contains_key("ocs-apirequest") {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    let host = headers.get(header::HOST).and_then(|host| host.to_str().ok()).unwrap_or_default();
    let push = json!({ "type": ["files"], "endpoints": { "websocket": format!("ws://{host}/push/ws") } });
    let all = if lock(&control.cloud).listeners.is_some() { json!({ "notify_push": push }) } else { json!({}) };
    json!({ "ocs": { "data": { "capabilities": all } } }).to_string().into_response()
}

async fn listen(State(control): State<Arc<Control>>, upgrade: WebSocketUpgrade) -> Response {
    let Some(mut news) = lock(&control.cloud).listeners.as_ref().map(broadcast::Sender::subscribe) else {
        return StatusCode::BAD_GATEWAY.into_response();
    };
    upgrade.on_upgrade(async move |mut socket| {
        let (Some(Ok(_)), Some(Ok(password))) = (socket.recv().await, socket.recv().await) else { return };
        let password = password.to_text().unwrap_or_default().to_owned();
        let known = lock(&control.cloud).passwords.clone();
        if !known.is_empty() && !known.contains(&password) {
            let _ = socket.send("err: Invalid credentials".into()).await;
            return;
        }
        let _ = socket.send("authenticated".into()).await;
        while news.recv().await.is_ok() {
            let _ = socket.send("notify_activity".into()).await;
            let _ = socket.send("notify_file".into()).await;
        }
    })
}

async fn forget(State(control): State<Arc<Control>>, headers: HeaderMap) -> StatusCode {
    if !control.signed_in(&headers) || !headers.contains_key("ocs-apirequest") {
        return StatusCode::UNAUTHORIZED;
    }
    lock(&control.cloud).passwords.clear();
    StatusCode::OK
}
