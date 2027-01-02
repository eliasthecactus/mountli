//! The web client: the same interface and the same engine, in a browser.
//!
//! On the computer it runs on, whoever wants in needs the secret from the address that `mountli serve` prints. The page
//! trades it for a cookie, and the secret disappears from the address bar. For other devices there is a password, and
//! Mountli does not start for them without one and without HTTPS.

mod content;
mod door;
mod guard;
mod pages;
pub mod password;
mod sessions;

use std::{
    io,
    net::{IpAddr, SocketAddr},
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};

use axum::{
    Extension, Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, FromRequest, Path, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
};
use hyper::{
    body::Incoming,
    service::{Service, service_fn},
};
use hyper_util::{
    rt::{TokioIo, TokioTimer},
    server::graceful::GracefulShutdown,
    service::TowerToHyperService,
};
use mountli_engine::{Engine, Error};
use serde::Deserialize;
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::{net::TcpListener, sync::Semaphore, task::JoinSet};

use door::{Door, HELLO, Peer};
use guard::Site;
use sessions::{Sessions, Tries};

/// What somebody may ask who may only look.
const LOOKING: [&str; 7] =
    ["files.find", "files.list", "files.space", "files.trash", "files.versions", "overview", "ready"];
/// What belongs to no location and is open to everybody who is signed in.
const OPEN: [&str; 2] = ["overview", "ready"];
/// Checking a password takes memory and time, so there are never more at once.
const CHECKS: usize = 2;
/// And only so many wait for their turn. Somebody with many addresses must not make the line endless.
const WAITING: usize = 30;
/// So many connections are open at once. The others wait, because a system has only so many files for a program.
const OPEN_DOORS: usize = 200;
/// A browser that asks nothing for this long has to knock again.
const SILENCE: Duration = Duration::from_secs(30);
/// A film that somebody watches must not keep the server from ending.
const LAST_ANSWERS: Duration = Duration::from_secs(5);

pub struct Options {
    pub listen: SocketAddr,
    /// The address that people type, such as `https://files.example.ch`. Without it, only this computer gets in.
    pub address: Option<String>,
    /// The certificate and its key. Without them, a proxy has to take care of HTTPS.
    pub certificate: Option<(PathBuf, PathBuf)>,
    /// The folder where the password is, see [`password::set`].
    pub data: Option<PathBuf>,
    /// Something in front of Mountli takes care of HTTPS, such as Caddy. Only needed where others can reach Mountli
    /// past it, as inside a container.
    pub proxy: bool,
    /// Names or numbers of the locations that the browser shows. Empty for all of them.
    pub only: Vec<String>,
    /// Nobody changes anything through the browser.
    pub read_only: bool,
}

impl Options {
    /// Only for the computer it runs on. Port 0 takes any free one.
    pub fn local(port: u16) -> Self {
        let listen = SocketAddr::from(([127, 0, 0, 1], port));
        let (address, certificate, data, only) = (None, None, None, Vec::new());
        Self { listen, address, certificate, data, proxy: false, only, read_only: false }
    }

    /// Nothing that others can reach starts without protection.
    fn site(&self) -> Result<Site, String> {
        let Some(address) = &self.address else {
            return match self.listen.ip().is_loopback() {
                true if self.certificate.is_none() => Ok(Site::Local),
                true => Err("A certificate needs the address that it belongs to. Add --address.".to_owned()),
                false => Err(format!(
                    "Other devices could reach {}. Mountli needs to know its address for them, and it has to begin \
                     with https. Add --address.",
                    self.listen
                )),
            };
        };
        let site = Site::public(address)?;
        if self.certificate.is_none() && !self.proxy && !self.listen.ip().is_loopback() {
            return Err(format!(
                "Other devices could reach {} without HTTPS. Add --certificate and --key, or --proxy if a proxy in \
                 front of Mountli takes care of it.",
                self.listen
            ));
        }
        if !self.data.as_deref().is_some_and(password::exists) {
            return Err("Other devices need a password. Set one with: mountli password".to_owned());
        }
        Ok(site)
    }
}

/// Everything a request needs to know.
#[derive(Clone)]
struct App {
    engine: Arc<Engine>,
    site: Site,
    /// Printed once for the person who started the server. Only for this computer.
    secret: Option<Arc<str>>,
    data: Option<Arc<std::path::Path>>,
    sessions: Arc<Sessions>,
    tries: Arc<Tries>,
    checks: Arc<Semaphore>,
    waiting: Arc<Semaphore>,
    /// Browsers send a cookie to every port of a computer, so the name keeps two servers apart.
    cookie: Arc<str>,
    /// A proxy is in front, and only it knows who is asking.
    proxy: bool,
    /// It was said that the proxy does not tell. Once is enough.
    warned: Arc<AtomicBool>,
    /// The locations that this door leads to, if not all of them.
    only: Option<Arc<[String]>>,
    read_only: bool,
}

pub struct Server {
    door: Door,
    app: App,
    port: u16,
}

impl Server {
    pub async fn bind(engine: Arc<Engine>, options: Options) -> io::Result<Self> {
        let site = options.site().map_err(io::Error::other)?;
        let tls = options.certificate.as_ref().map(|(chain, key)| door::certificate(chain, key)).transpose()?;
        let listener = TcpListener::bind(options.listen).await?;
        let port = listener.local_addr()?.port();
        let app = App::new(engine, site, port, options)?;
        Ok(Self { door: Door::new(listener, tls, app.proxy), app, port })
    }

    pub fn engine(&self) -> Arc<Engine> {
        self.app.engine.clone()
    }

    /// The address to open. What follows the `#` never leaves the browser, so it is in no log.
    pub fn address(&self) -> String {
        match (&self.app.site, &self.app.secret) {
            (Site::Public { origin, .. }, _) => origin.to_string(),
            (Site::Local, secret) => format!("http://127.0.0.1:{}/#{}", self.port, secret.as_deref().unwrap_or("")),
        }
    }

    pub async fn run(self, stop: impl Future<Output = ()> + Send + 'static) -> io::Result<()> {
        let Self { mut door, app, .. } = self;
        let router = router(app);
        let mut http = hyper::server::conn::http1::Builder::new();
        http.timer(TokioTimer::new()).header_read_timeout(SILENCE);
        let (ending, mut open) = (GracefulShutdown::new(), JoinSet::new());
        tokio::pin!(stop);
        loop {
            let guest = tokio::select! {
                () = &mut stop => break,
                Some(_) = open.join_next() => continue,
                guest = door.next(), if open.len() < OPEN_DOORS => guest,
            };
            let (router, peer) = (TowerToHyperService::new(router.clone()), guest.peer);
            let service = service_fn(move |mut request: hyper::Request<Incoming>| {
                request.extensions_mut().insert(ConnectInfo(peer));
                router.call(request)
            });
            let connection = ending.watch(http.serve_connection(TokioIo::new(guest.stream), service));
            open.spawn(async move {
                // How a browser leaves is its own business.
                let _ = connection.await;
                drop(guest.place);
            });
        }
        drop(door);
        let _ = tokio::time::timeout(LAST_ANSWERS, ending.shutdown()).await;
        Ok(())
    }
}

impl App {
    fn new(engine: Arc<Engine>, site: Site, port: u16, options: Options) -> io::Result<Self> {
        let public = site != Site::Local;
        let only = if options.only.is_empty() { None } else { Some(chosen(&engine, &options.only)?) };
        Ok(Self {
            engine,
            secret: if public { None } else { Some(random()?.into()) },
            data: options.data.map(Into::into),
            sessions: Arc::default(),
            tries: Arc::default(),
            checks: Arc::new(Semaphore::new(CHECKS)),
            waiting: Arc::new(Semaphore::new(WAITING)),
            // A browser takes a name with this start only over HTTPS, and from nobody but this server.
            cookie: if public { "__Host-mountli".into() } else { format!("mountli-{port}").into() },
            site,
            proxy: public && options.certificate.is_none(),
            warned: Arc::default(),
            only,
            read_only: options.read_only,
        })
    }

    /// The number of the session.
    fn session(&self, headers: &HeaderMap) -> Option<String> {
        if self.site != Site::Local {
            self.sessions.only_since(self.data.as_deref().and_then(password::since));
        }
        headers
            .get_all(header::COOKIE)
            .iter()
            .filter_map(|line| line.to_str().ok())
            .flat_map(|line| line.split(';'))
            .filter_map(|pair| pair.trim().split_once('='))
            .filter(|(name, _)| **name == *self.cookie)
            .find_map(|(_, value)| self.sessions.find(value))
    }

    fn leads_to(&self, location: &str) -> bool {
        self.only.as_ref().is_none_or(|only| only.iter().any(|id| id == location))
    }

    /// What somebody may not do here, in words for a person.
    fn refuses(&self, call: &str, params: &Value) -> Option<Response> {
        if self.read_only && !LOOKING.contains(&call) {
            return Some(only_looking());
        }
        // A login only ever goes into Mountli from here. A browser that somebody has left open must not take all of them.
        if call == "locations.export" && params.get("password").is_some_and(|password| !password.is_null()) {
            let message = "The logins do not leave through a browser. Use the app, or mountli export --logins.";
            return Some(
                (StatusCode::FORBIDDEN, Json(json!({ "code": "refused", "message": message }))).into_response(),
            );
        }
        // Whoever knows the password sees the locations, and not everything else on the computer that serves them.
        if self.site != Site::Local && mountli_engine::asks_for_this_computer(params) {
            let message = "A folder of the server itself can only be added there, with the app or with mountli add.";
            return Some(
                (StatusCode::FORBIDDEN, Json(json!({ "code": "refused", "message": message }))).into_response(),
            );
        }
        self.only.as_ref()?;
        // Whoever sees only some of the locations does not decide about Mountli as a whole either.
        let about_one = call.starts_with("files.") || call == "conflict.decide" || call == "location.retry";
        let allowed = match params.get("id").and_then(Value::as_str) {
            Some(id) => about_one && self.leads_to(id),
            None => OPEN.contains(&call),
        };
        if allowed {
            return None;
        }
        let message = "This is not possible here. The server shows only some of the locations.";
        Some((StatusCode::FORBIDDEN, Json(json!({ "code": "refused", "message": message }))).into_response())
    }

    /// An overview says what a person can do and see, and through this door that can be less.
    fn fitting(&self, mut value: Value) -> Value {
        if value.get("locations").is_none() {
            return value;
        }
        if self.site != Site::Local {
            // The browser of another device does not find the way back.
            value["signIn"]["here"] = json!(false);
            value["can"]["local"] = json!(false);
        }
        if let Some(locations) = value["locations"].as_array_mut() {
            locations.retain(|location| location["id"].as_str().is_some_and(|id| self.leads_to(id)));
            if self.read_only {
                locations.iter_mut().for_each(|location| location["readOnly"] = json!(true));
            }
        }
        if (self.read_only || self.only.is_some())
            && let Some(can) = value["can"].as_object_mut()
        {
            can.insert("manage".to_owned(), json!(false));
            can.insert("pause".to_owned(), json!(false));
            if self.read_only {
                can.insert("keep".to_owned(), json!(false));
            }
        }
        value
    }

    fn has_password(&self) -> bool {
        self.data.as_deref().is_some_and(password::exists)
    }

    /// Who is asking. A proxy adds the address that it sees at the end, and everything before that could be invented.
    fn from(&self, peer: Peer, headers: &HeaderMap) -> IpAddr {
        let near = match peer.0.to_canonical() {
            IpAddr::V4(four) => four.is_loopback() || four.is_private(),
            IpAddr::V6(six) => six.is_loopback() || six.is_unique_local(),
        };
        let named = headers.get_all("x-forwarded-for").iter().next_back().and_then(|line| line.to_str().ok());
        let named = named.and_then(|line| line.rsplit(',').next()?.trim().parse().ok());
        if self.proxy && named.is_none() && !self.warned.swap(true, Ordering::Relaxed) {
            tracing::warn!("the proxy does not send X-Forwarded-For, so wrong passwords of one person slow down all");
        }
        named.filter(|_| self.proxy && near).unwrap_or(peer.0)
    }

    /// Lets somebody in, unless there is another password by now than the one from `password`.
    fn welcome(&self, headers: &HeaderMap, password: Option<SystemTime>) -> Option<Response> {
        let Ok(token) = self.sessions.begin(device(headers), password) else {
            return Some(StatusCode::INTERNAL_SERVER_ERROR.into_response());
        };
        Some((StatusCode::NO_CONTENT, [(header::SET_COOKIE, self.cookie(&token?, ""))]).into_response())
    }

    fn cookie(&self, value: &str, more: &str) -> String {
        let secure = if self.site == Site::Local { "" } else { "; Secure" };
        format!("{}={value}; Path=/; HttpOnly; SameSite=Strict{secure}{more}", self.cookie)
    }
}

/// The numbers of the locations with these names.
fn chosen(engine: &Engine, names: &[String]) -> io::Result<Arc<[String]>> {
    let locations = engine.overview().map_err(io::Error::other)?.locations;
    let number = |name: &String| {
        let found = locations.iter().find(|location| location.name == *name || location.id == *name);
        found
            .map(|location| location.id.clone())
            .ok_or_else(|| io::Error::other(format!("There is no location named {name:?}. See: mountli status")))
    };
    names.iter().map(number).collect()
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

/// Enough to recognise the device in a list, such as "Firefox on Windows".
fn device(headers: &HeaderMap) -> String {
    let agent = headers.get(header::USER_AGENT).and_then(|agent| agent.to_str().ok()).unwrap_or_default();
    let first =
        |known: &[(&str, &'static str)]| known.iter().find(|(sign, _)| agent.contains(sign)).map(|(_, name)| *name);
    let browser = first(&[
        ("Edg", "Edge"),
        ("OPR/", "Opera"),
        ("Firefox/", "Firefox"),
        ("FxiOS/", "Firefox"),
        ("Chrome/", "Chrome"),
        ("CriOS/", "Chrome"),
        ("Safari/", "Safari"),
    ]);
    let system = first(&[
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Android", "Android"),
        ("CrOS", "ChromeOS"),
        ("Windows", "Windows"),
        ("Mac OS X", "Mac"),
        ("Linux", "Linux"),
    ]);
    match (browser, system) {
        (Some(browser), Some(system)) => format!("{browser} on {system}"),
        (Some(name), None) | (None, Some(name)) => name.to_owned(),
        (None, None) => "A browser".to_owned(),
    }
}

fn router(app: App) -> Router {
    // Nothing in here answers anybody who is not signed in, and nothing outside of it knows a file.
    let inside = Router::new()
        .route("/api/call/{name}", post(call))
        .route("/api/files/{location}/{id}", get(content::download).put(content::upload))
        .route("/api/sessions", get(devices).delete(end_others))
        .route("/api/sessions/{id}", delete(end))
        .route_layer(middleware::from_fn_with_state(app.clone(), signed_in));
    Router::new()
        .route("/api/session", get(door_sign).post(sign_in).delete(sign_out))
        .merge(inside)
        .fallback(pages::serve)
        .layer(DefaultBodyLimit::max(64 * 1024))
        .layer(middleware::from_fn_with_state(app.site.clone(), guard::protect))
        .with_state(app)
}

/// The number of the session that asks.
#[derive(Clone)]
struct This(String);

async fn signed_in(State(app): State<App>, mut request: Request, next: Next) -> Response {
    let Some(session) = app.session(request.headers()) else { return StatusCode::UNAUTHORIZED.into_response() };
    request.extensions_mut().insert(This(session));
    next.run(request).await
}

/// What a browser may know before it is inside.
async fn door_sign(State(app): State<App>, headers: HeaderMap) -> Json<Value> {
    Json(json!({ "signedIn": app.session(&headers).is_some(), "password": app.has_password() }))
}

#[derive(Deserialize)]
#[serde(untagged)]
enum SignIn {
    Secret { secret: String },
    Password { password: String },
}

async fn sign_in(State(app): State<App>, ConnectInfo(peer): ConnectInfo<Peer>, request: Request) -> Response {
    let headers = request.headers().clone();
    // Nobody has to know anything to come this far, so nobody may take all day for it.
    let given = match tokio::time::timeout(HELLO, Json::<SignIn>::from_request(request, &())).await {
        Ok(Ok(Json(given))) => given,
        Ok(Err(wrong)) => return wrong.into_response(),
        Err(_) => return StatusCode::REQUEST_TIMEOUT.into_response(),
    };
    let password = match given {
        SignIn::Secret { secret } if app.secret.as_deref().is_some_and(|known| same(&secret, known)) => {
            return app.welcome(&headers, None).unwrap_or_else(|| StatusCode::UNAUTHORIZED.into_response());
        }
        SignIn::Secret { .. } => return StatusCode::UNAUTHORIZED.into_response(),
        SignIn::Password { password } => password,
    };
    let no = |status: StatusCode, code: &str, message: String| {
        (status, Json(json!({ "code": code, "message": message }))).into_response()
    };
    let Some(data) = app.data.clone().filter(|_| app.has_password()) else {
        return no(
            StatusCode::UNAUTHORIZED,
            "password",
            "There is no password. Set one with: mountli password".to_owned(),
        );
    };
    let from = app.from(peer, &headers);
    if let Err(wait) = app.tries.begin(from) {
        let seconds = wait.as_secs() + 1;
        let mut answer = no(
            StatusCode::TOO_MANY_REQUESTS,
            "slow",
            format!("Too many wrong passwords. Try again in {seconds} seconds."),
        );
        answer.headers_mut().insert(header::RETRY_AFTER, seconds.into());
        return answer;
    }
    let Ok(_place) = app.waiting.try_acquire() else {
        let busy = "Too many people sign in at the moment. Try again in a few seconds.";
        return no(StatusCode::SERVICE_UNAVAILABLE, "slow", busy.to_owned());
    };
    let Ok(_turn) = app.checks.acquire().await else { return StatusCode::SERVICE_UNAVAILABLE.into_response() };
    let before = password::since(&data);
    let checked = data.clone();
    match tokio::task::spawn_blocking(move || password::fits(&checked, &password)).await {
        Ok(Ok(true)) => {
            app.tries.right(from);
            // Forgets everybody of an older password first, so that it does not happen right after this.
            app.session(&headers);
            // Checking takes a while, and in the meantime there can be a new password.
            match app.welcome(&headers, before) {
                Some(welcome) => welcome,
                None => no(StatusCode::UNAUTHORIZED, "password", "This is not the password.".to_owned()),
            }
        }
        Ok(Ok(false)) => {
            tracing::warn!("somebody tried a wrong password");
            no(StatusCode::UNAUTHORIZED, "password", "This is not the password.".to_owned())
        }
        _ => no(StatusCode::INTERNAL_SERVER_ERROR, "password", "The password cannot be read.".to_owned()),
    }
}

async fn sign_out(State(app): State<App>, headers: HeaderMap) -> Response {
    if let Some(session) = app.session(&headers) {
        app.sessions.end(&session);
    }
    (StatusCode::NO_CONTENT, [(header::SET_COOKIE, app.cookie("", "; Max-Age=0"))]).into_response()
}

async fn devices(State(app): State<App>, Extension(This(session)): Extension<This>) -> Json<Value> {
    Json(json!(app.sessions.list(&session)))
}

async fn end(State(app): State<App>, Path(id): Path<String>) -> StatusCode {
    app.sessions.end(&id);
    StatusCode::NO_CONTENT
}

async fn end_others(State(app): State<App>, Extension(This(session)): Extension<This>) -> StatusCode {
    app.sessions.end_others(&session);
    StatusCode::NO_CONTENT
}

async fn call(State(app): State<App>, Path(name): Path<String>, Json(params): Json<Value>) -> Response {
    if let Some(refusal) = app.refuses(&name, &params) {
        return refusal;
    }
    let engine = app.engine.clone();
    match tokio::task::spawn_blocking(move || engine.call(&name, params)).await {
        Ok(Ok(value)) => Json(app.fitting(value)).into_response(),
        Ok(Err(error)) => problem(&error),
        Err(error) => {
            tracing::error!("a call ended early: {error}");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

fn only_looking() -> Response {
    let message = "Nothing can be changed here. The server was started with --read-only.";
    (StatusCode::FORBIDDEN, Json(json!({ "code": "read-only", "message": message }))).into_response()
}

fn problem(error: &Error) -> Response {
    let status = match error {
        Error::UnknownCall(_) | Error::Unknown | Error::Storage(mountli_storage::Error::Absent) => {
            StatusCode::NOT_FOUND
        }
        Error::Invalid { .. } => StatusCode::BAD_REQUEST,
        _ => StatusCode::INTERNAL_SERVER_ERROR,
    };
    (status, Json(error)).into_response()
}

#[cfg(test)]
mod tests;
