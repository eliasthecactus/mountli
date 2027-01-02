use std::{net::Ipv4Addr, path::Path as FilePath, sync::LazyLock};

use axum::{
    body::{Body, Bytes},
    http::{Method, Request},
};
use http_body_util::BodyExt;
use mountli_engine::{system::Nothing, vault::KeyFile};
use mountli_files::Files;
use mountli_testserver::TestServer;
use tower::ServiceExt;

use super::*;

/// A new one at every run.
static PASSWORD: LazyLock<String> = LazyLock::new(|| random().unwrap());

fn examples(options: Options) -> App {
    let site = options.site().unwrap();
    App::new(Arc::new(Engine::with_examples().unwrap()), site, 8717, options).unwrap()
}

fn public(data: &FilePath) -> Options {
    password::set(data, &PASSWORD).unwrap();
    let address = Some("https://files.example.ch".to_owned());
    Options { address, data: Some(data.to_owned()), ..Options::local(0) }
}

fn request(method: Method, path: &str, cookie: Option<&str>, body: impl Into<Body>) -> Request<Body> {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header(header::HOST, "127.0.0.1:8717")
        .header(header::CONTENT_TYPE, "application/json")
        .extension(ConnectInfo(Peer(Ipv4Addr::LOCALHOST.into())));
    if let Some(cookie) = cookie {
        request = request.header(header::COOKIE, cookie);
    }
    request.body(body.into()).unwrap()
}

fn post(path: &str, cookie: Option<&str>, body: &Value) -> Request<Body> {
    request(Method::POST, path, cookie, body.to_string())
}

/// The same, as it comes from the public address.
fn outside(mut request: Request<Body>, from: &str) -> Request<Body> {
    request.headers_mut().insert(header::HOST, "files.example.ch".parse().unwrap());
    request.headers_mut().insert("x-forwarded-for", from.parse().unwrap());
    request
}

async fn send(app: &App, request: Request<Body>) -> Response {
    router(app.clone()).oneshot(request).await.unwrap()
}

async fn bytes(answer: Response) -> Bytes {
    answer.into_body().collect().await.unwrap().to_bytes()
}

async fn json_of(answer: Response) -> Value {
    serde_json::from_slice(&bytes(answer).await).unwrap()
}

/// What a browser sends back.
fn cookie(answer: &Response) -> String {
    answer.headers()[header::SET_COOKIE].to_str().unwrap().split(';').next().unwrap().to_owned()
}

fn inside(app: &App) -> String {
    format!("{}={}", app.cookie, app.sessions.begin("Test".to_owned(), None).unwrap().unwrap())
}

#[tokio::test]
async fn the_secret_opens_the_door_and_nothing_else_does() {
    let app = examples(Options::local(0));
    let secret = app.secret.clone().unwrap();
    for wrong in [json!({ "secret": "" }), json!({ "secret": "0" }), json!({ "password": &*secret })] {
        assert_eq!(send(&app, post("/api/session", None, &wrong)).await.status(), StatusCode::UNAUTHORIZED);
    }
    let answer = send(&app, post("/api/session", None, &json!({ "secret": &*secret }))).await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    let set = answer.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(set.contains("HttpOnly") && set.contains("SameSite=Strict") && !set.contains(&*secret));

    let answer = send(&app, post("/api/call/overview", Some(&cookie(&answer)), &json!({}))).await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json_of(answer).await["examples"], true);
}

#[tokio::test]
async fn nothing_works_without_a_session() {
    let app = examples(Options::local(0));
    let known = inside(&app);
    let token = known.split_once('=').unwrap().1;
    let session = app.sessions.find(token).unwrap();
    let cookies = [
        None,
        Some(String::new()),
        Some("mountli-8717=".to_owned()),
        Some(format!("mountli-8717={}", app.secret.as_deref().unwrap())),
        Some(format!("mountli-8717={session}")),
        Some(format!("mountli-1={token}")),
    ];
    for cookie in cookies {
        for (method, path) in [
            (Method::POST, "/api/call/overview"),
            (Method::GET, "/api/files/a/2"),
            (Method::PUT, "/api/files/a/1?name=b"),
            (Method::GET, "/api/sessions"),
            (Method::DELETE, "/api/sessions"),
            (Method::DELETE, "/api/sessions/a"),
        ] {
            let answer = send(&app, request(method, path, cookie.as_deref(), "{}")).await;
            assert_eq!(answer.status(), StatusCode::UNAUTHORIZED, "{path}");
        }
    }
    let answer = send(&app, post("/api/call/overview", Some(&format!("theme=1; {known}")), &json!({}))).await;
    assert_eq!(answer.status(), StatusCode::OK);
}

#[tokio::test]
async fn problems_have_a_fitting_status() {
    let app = examples(Options::local(0));
    let cookie = inside(&app);
    let status =
        async |path, body: &str| send(&app, request(Method::POST, path, Some(&cookie), body.to_owned())).await.status();
    assert_eq!(status("/api/call/nothing", "{}").await, StatusCode::NOT_FOUND);
    assert_eq!(status("/api/call/settings.set", "{}").await, StatusCode::BAD_REQUEST);
    assert_eq!(status("/api/call/overview", "{").await, StatusCode::BAD_REQUEST);
    assert_eq!(status("/api/call/overview", &"1".repeat(70_000)).await, StatusCode::PAYLOAD_TOO_LARGE);
}

#[test]
fn nothing_that_others_can_reach_starts_without_protection() {
    let dir = tempfile::tempdir().unwrap();
    let why = |options: &Options| options.site().unwrap_err();
    let everywhere = || SocketAddr::from(([0, 0, 0, 0], 8717));
    assert_eq!(Options::local(0).site(), Ok(Site::Local));
    assert!(why(&Options { listen: everywhere(), ..Options::local(0) }).contains("--address"));

    let address = Some("https://files.example.ch".to_owned());
    let data = Some(dir.path().to_owned());
    let mut options = Options { address, data, ..Options::local(0) };
    assert!(why(&options).contains("mountli password"));
    password::set(dir.path(), &PASSWORD).unwrap();
    assert!(options.site().is_ok(), "a proxy on the same computer");
    options.listen = everywhere();
    assert!(why(&options).contains("--certificate"));
    options.proxy = true;
    assert!(options.site().is_ok());
    options.proxy = false;
    options.certificate = Some(("a".into(), "b".into()));
    assert!(options.site().is_ok());
    options.address = Some("http://files.example.ch".to_owned());
    assert!(options.site().is_err());
}

#[tokio::test]
async fn a_password_opens_the_public_address_and_guessing_gets_slow() {
    let dir = tempfile::tempdir().unwrap();
    let app = examples(public(dir.path()));
    assert!(app.secret.is_none(), "the password is the only way in");
    let enter = async |password: &str, from: &str| {
        send(&app, outside(post("/api/session", None, &json!({ "password": password })), from)).await
    };
    let sign = json_of(send(&app, outside(request(Method::GET, "/api/session", None, ""), "192.0.2.1")).await).await;
    assert_eq!(sign, json!({ "signedIn": false, "password": true }));

    let answer = enter(&PASSWORD, "192.0.2.1").await;
    assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    let set = answer.headers()[header::SET_COOKIE].to_str().unwrap();
    assert!(set.starts_with("__Host-mountli=") && set.contains("; Secure") && !set.contains("Domain"), "{set}");
    let known = cookie(&answer);
    let overview = send(&app, outside(post("/api/call/overview", Some(&known), &json!({})), "192.0.2.1")).await;
    assert_eq!(overview.status(), StatusCode::OK);

    for _ in 0..3 {
        assert_eq!(enter("a wrong password", "192.0.2.1, 192.0.2.66").await.status(), StatusCode::UNAUTHORIZED);
    }
    // What somebody writes in front of the address that the proxy has seen does not help.
    let answer = enter(&PASSWORD, "192.0.2.77, 192.0.2.66").await;
    assert_eq!(answer.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(answer.headers().contains_key(header::RETRY_AFTER));
    assert_eq!(enter(&PASSWORD, "192.0.2.77").await.status(), StatusCode::NO_CONTENT, "others are not affected");

    let next = random().unwrap();
    password::set(dir.path(), &next).unwrap();
    let overview = send(&app, outside(post("/api/call/overview", Some(&known), &json!({})), "192.0.2.1")).await;
    assert_eq!(overview.status(), StatusCode::UNAUTHORIZED, "a new password ends what the old one has opened");
    assert_eq!(enter(&PASSWORD, "192.0.2.1").await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(enter(&next, "192.0.2.1").await.status(), StatusCode::NO_CONTENT);

    // Not even with the right name, because this computer is no exception.
    let answer = send(&app, post("/api/session", None, &json!({ "password": *PASSWORD }))).await;
    assert_eq!(answer.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn sessions_can_be_seen_and_ended() {
    let app = examples(Options::local(0));
    let (mine, other) = (inside(&app), inside(&app));
    let works = async |cookie: &str| {
        send(&app, post("/api/call/overview", Some(cookie), &json!({}))).await.status() == StatusCode::OK
    };
    let list = json_of(send(&app, request(Method::GET, "/api/sessions", Some(&mine), "")).await).await;
    assert_eq!((list.as_array().unwrap().len(), &list[0]["this"], &list[1]["this"]), (2, &json!(true), &json!(false)));
    assert!(!list.to_string().contains(other.split_once('=').unwrap().1), "the list opens nothing");

    let path = format!("/api/sessions/{}", list[1]["id"].as_str().unwrap());
    send(&app, request(Method::DELETE, &path, Some(&mine), "")).await;
    assert!(works(&mine).await && !works(&other).await);
    let third = inside(&app);
    send(&app, request(Method::DELETE, "/api/sessions", Some(&mine), "")).await;
    assert!(works(&mine).await && !works(&third).await);
    let answer = send(&app, request(Method::DELETE, "/api/session", Some(&mine), "")).await;
    assert!(answer.headers()[header::SET_COOKIE].to_str().unwrap().contains("Max-Age=0"));
    assert!(!works(&mine).await);
}

#[test]
fn a_device_has_a_name_that_people_know() {
    let name = |agent: &str| {
        let mut headers = HeaderMap::new();
        headers.insert(header::USER_AGENT, agent.parse().unwrap());
        device(&headers)
    };
    let edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36 Edg/131.0.0.0";
    let phone = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
    assert_eq!(name(edge), "Edge on Windows");
    assert_eq!(name(phone), "Safari on iPhone");
    assert_eq!(name("curl/8.7.1"), "A browser");
}

/// A server with two locations in it. The first one is called "Cloud" and the second one "Private".
struct Cloud {
    server: TestServer,
    _dir: tempfile::TempDir,
    app: App,
    cookie: String,
    ids: Vec<String>,
}

impl Cloud {
    async fn new(options: impl FnOnce(&mut Options) + Send + 'static) -> Self {
        let setup = tokio::task::spawn_blocking(|| {
            let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
            server.control.write("/Film.mp4", (0..700_000_u32).map(|at| at as u8).collect::<Vec<_>>());
            server.control.write("/page.html", "<script>alert(1)</script>");
            server.control.write("/Grüsse \"an\" alle.txt", "hello");
            let key = Box::new(KeyFile(dir.path().join("vault.key")));
            let engine = Engine::open(dir.path(), Box::new(Nothing), key).unwrap();
            engine.start().unwrap();
            for name in ["Cloud", "Private"] {
                let form = json!({
                    "name": name, "provider": "webdav", "options": { "address": server.address() },
                    "secrets": { "password": "secret" },
                });
                engine.call("location.add", json!({ "form": form })).unwrap();
            }
            let ids: Vec<_> = engine.overview().unwrap().locations.into_iter().map(|location| location.id).collect();
            let mut set = Options::local(0);
            options(&mut set);
            let app = App::new(Arc::new(engine), Site::Local, 8717, set).unwrap();
            (server, dir, app, ids)
        });
        let (server, _dir, app, ids) = setup.await.unwrap();
        let cookie = inside(&app);
        Self { server, _dir, app, cookie, ids }
    }

    async fn call(&self, name: &str, params: Value) -> Response {
        send(&self.app, post(&format!("/api/call/{name}"), Some(&self.cookie), &params)).await
    }

    async fn number(&self, name: &str) -> u64 {
        let listing = json_of(self.call("files.list", json!({ "id": self.ids[0] })).await).await;
        let entries = listing["entries"].as_array().unwrap();
        entries.iter().find(|entry| entry["name"] == name).unwrap()["id"].as_u64().unwrap()
    }

    async fn get(&self, file: u64, more: &str, headers: &[(header::HeaderName, &str)]) -> Response {
        let path = format!("/api/files/{}/{file}{more}", self.ids[0]);
        let mut request = request(Method::GET, &path, Some(&self.cookie), "");
        for (name, value) in headers {
            request.headers_mut().insert(name, value.parse().unwrap());
        }
        send(&self.app, request).await
    }

    async fn put(&self, name: &str, more: &str, content: &'static str) -> Response {
        let path = format!("/api/files/{}/{}?name={name}{more}", self.ids[0], Files::ROOT);
        let mut request = request(Method::PUT, &path, Some(&self.cookie), content);
        request.headers_mut().insert("x-modified", "1700000000".parse().unwrap());
        send(&self.app, request).await
    }

    async fn arrives(&self, path: &str, content: &str) {
        for _ in 0..200 {
            if self.server.control.read(path).is_some_and(|found| found == content) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        panic!("{path} is not on the server: {:?}", self.server.control.all().keys());
    }

    /// An engine waits for its work, which is nothing for a thread that runs others.
    async fn end(self) {
        tokio::task::spawn_blocking(move || drop(self)).await.unwrap();
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_file_arrives_whole_and_in_parts() {
    let cloud = Cloud::new(|_| {}).await;
    let film = cloud.number("Film.mp4").await;
    let whole: Vec<u8> = (0..700_000_u32).map(|at| at as u8).collect();

    let answer = cloud.get(film, "", &[]).await;
    assert_eq!(
        (answer.status(), &answer.headers()[header::CONTENT_LENGTH]),
        (StatusCode::OK, &"700000".parse().unwrap())
    );
    assert!(answer.headers()[header::CONTENT_DISPOSITION].to_str().unwrap().starts_with("attachment"));
    let mark = answer.headers()[header::ETAG].to_str().unwrap().to_owned();
    assert_eq!(bytes(answer).await, whole);

    let part = [(header::RANGE, "bytes=300000-599999"), (header::IF_RANGE, mark.as_str())];
    let answer = cloud.get(film, "?show=true", &part).await;
    assert_eq!(answer.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(answer.headers()[header::CONTENT_RANGE], "bytes 300000-599999/700000");
    assert_eq!(answer.headers()[header::CONTENT_TYPE], "video/mp4");
    assert_eq!(bytes(answer).await, whole[300_000..600_000]);

    // The file has changed since the beginning was fetched, so the rest would not fit.
    let answer = cloud.get(film, "", &[(header::RANGE, "bytes=5-"), (header::IF_RANGE, "\"old\"")]).await;
    assert_eq!(answer.status(), StatusCode::OK);
    drop(answer);
    let answer = cloud.get(film, "", &[(header::RANGE, "bytes=700000-")]).await;
    assert_eq!(answer.status(), StatusCode::RANGE_NOT_SATISFIABLE);
    assert_eq!(cloud.get(9_999, "", &[]).await.status(), StatusCode::NOT_FOUND);
    cloud.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_page_from_a_storage_is_never_a_page_of_mountli() {
    let cloud = Cloud::new(|_| {}).await;
    let page = cloud.number("page.html").await;
    for (more, kind) in [("", "application/octet-stream"), ("?show=true", "text/plain; charset=utf-8")] {
        let answer = cloud.get(page, more, &[]).await;
        let headers = answer.headers();
        assert_eq!(headers[header::CONTENT_TYPE], kind);
        assert_eq!(headers[header::X_CONTENT_TYPE_OPTIONS], "nosniff");
        let policy = headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
        assert!(policy.contains("sandbox") && !policy.contains("script"), "{policy}");
        assert_eq!(headers["cross-origin-resource-policy"], "same-origin");
    }
    let answer = cloud.get(cloud.number("Grüsse \"an\" alle.txt").await, "", &[]).await;
    let name = "attachment; filename*=UTF-8''Gr%C3%BCsse%20%22an%22%20alle.txt";
    assert_eq!(answer.headers()[header::CONTENT_DISPOSITION], name);
    cloud.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_never_replaces_anything_unasked() {
    let cloud = Cloud::new(|_| {}).await;
    assert_eq!(cloud.put("Letter.txt", "", "one").await.status(), StatusCode::OK);
    cloud.arrives("/Letter.txt", "one").await;
    let answer = cloud.put("Letter.txt", "", "two").await;
    assert_eq!(answer.status(), StatusCode::CONFLICT);
    assert_eq!(json_of(answer).await["code"], "exists");

    assert_eq!(json_of(cloud.put("Letter.txt", "&there=both", "two").await).await["name"], "Letter (2).txt");
    cloud.arrives("/Letter (2).txt", "two").await;
    assert_eq!(cloud.put("Letter.txt", "&there=replace", "three").await.status(), StatusCode::OK);
    cloud.arrives("/Letter.txt", "three").await;
    for wrong in ["..", "a%2Fb", ""] {
        let status = cloud.put(wrong, "", "x").await.status();
        assert!(status.is_client_error() || status.is_server_error(), "{wrong:?}: {status}");
    }
    assert!(!cloud.server.control.all().keys().any(|path| path.contains("from-browser")));
    let left = std::fs::read_dir(cloud.app.engine.files(&cloud.ids[0]).unwrap().dir()).unwrap();
    assert!(!left.flatten().any(|entry| entry.file_name().to_string_lossy().contains("from-browser")));
    cloud.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_upload_that_breaks_off_leaves_nothing_behind() {
    let cloud = Cloud::new(|_| {}).await;
    let pieces = [Ok("half of a "), Err(io::Error::other("the browser is gone"))];
    let path = format!("/api/files/{}/{}?name=Half.txt", cloud.ids[0], Files::ROOT);
    let body = Body::from_stream(futures_util::stream::iter(pieces));
    let answer = send(&cloud.app, request(Method::PUT, &path, Some(&cloud.cookie), body)).await;
    assert!(answer.status().is_server_error());
    let listing = json_of(cloud.call("files.list", json!({ "id": cloud.ids[0] })).await).await;
    assert!(!listing.to_string().contains("Half"), "{listing}");
    cloud.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn folders_and_names_change_from_the_browser() {
    let cloud = Cloud::new(|_| {}).await;
    let id = &cloud.ids[0];
    assert_eq!(cloud.call("files.create", json!({ "id": id, "name": "Films" })).await.status(), StatusCode::OK);
    let (folder, film) = (cloud.number("Films").await, cloud.number("Film.mp4").await);
    let to = json!({ "id": id, "file": film, "folder": folder, "name": "Holiday.mp4" });
    assert_eq!(cloud.call("files.move", to).await.status(), StatusCode::OK);
    let page = cloud.number("page.html").await;
    assert_eq!(cloud.call("files.remove", json!({ "id": id, "file": page })).await.status(), StatusCode::OK);
    for _ in 0..200 {
        let all = cloud.server.control.all();
        if all.contains_key("/Films/Holiday.mp4") && !all.contains_key("/page.html") && !all.contains_key("/Film.mp4") {
            return cloud.end().await;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{:?}", cloud.server.control.all().keys());
}

#[tokio::test(flavor = "multi_thread")]
async fn whoever_may_only_look_changes_nothing() {
    let cloud = Cloud::new(|options| options.read_only = true).await;
    let id = &cloud.ids[0];
    let page = cloud.number("page.html").await;
    for (name, params) in [
        ("files.create", json!({ "id": id, "name": "New" })),
        ("files.move", json!({ "id": id, "file": page, "name": "b.html" })),
        ("files.remove", json!({ "id": id, "file": page })),
        ("files.keep", json!({ "id": id, "file": page, "keep": true })),
        ("files.recover", json!({ "id": id, "item": "page.html" })),
        ("location.remove", json!({ "id": id, "force": true })),
        ("settings.set", json!({ "settings": { "theme": "dark" } })),
        ("a.call.of.tomorrow", json!({})),
    ] {
        assert_eq!(cloud.call(name, params).await.status(), StatusCode::FORBIDDEN, "{name}");
    }
    assert_eq!(cloud.put("New.txt", "", "x").await.status(), StatusCode::FORBIDDEN);
    assert_eq!(cloud.get(page, "", &[]).await.status(), StatusCode::OK);
    let overview = json_of(cloud.call("overview", json!({})).await).await;
    assert_eq!((&overview["can"]["manage"], &overview["locations"][0]["readOnly"]), (&json!(false), &json!(true)));
    cloud.end().await;
}

#[tokio::test]
async fn nobody_opens_the_computer_behind_the_server() {
    let dir = tempfile::tempdir().unwrap();
    let app = examples(public(dir.path()));
    let form =
        json!({ "name": "All", "provider": "local", "options": { "folder": "/" }, "secrets": {}, "readOnly": false });
    let file =
        json!({ "mountli": 1, "locations": [{ "name": "All", "provider": "local", "options": {}, "limit": 0 }] });
    for params in [json!({ "form": form }), json!({ "text": file.to_string() })] {
        assert_eq!(app.refuses("location.add", &params).unwrap().status(), StatusCode::FORBIDDEN, "{params}");
    }
    // The same in other words. Whatever the engine would understand must not get through.
    let text = file.to_string().replace(r#""local""#, r#"{"local":null}"#);
    for params in [
        json!({ "form": { "name": "All", "provider": { "local": null }, "options": { "folder": "/" } } }),
        json!({ "form": ["All", "local", { "folder": "/" }] }),
        json!({ "form": ["All", { "local": null }, { "folder": "/" }] }),
        json!({ "text": text }),
    ] {
        assert_eq!(app.refuses("location.add", &params).unwrap().status(), StatusCode::FORBIDDEN, "{params}");
    }
    let other = json!({ "form": { "name": "a", "provider": "webdav", "options": { "folder": "local" } } });
    assert!(app.refuses("location.add", &other).is_none());
    let here = examples(Options::local(0));
    assert!(here.refuses("location.add", &json!({ "form": form })).is_none(), "the same person sits at this computer");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_was_not_chosen_does_not_exist() {
    let cloud = Cloud::new(|options| options.only = vec!["Cloud".to_owned()]).await;
    let (shown, hidden) = (&cloud.ids[0], &cloud.ids[1]);
    let overview = json_of(cloud.call("overview", json!({})).await).await;
    assert_eq!(overview["locations"].as_array().unwrap().len(), 1);
    assert!(!overview.to_string().contains("Private"));
    let status = async |name, params| cloud.call(name, params).await.status();
    assert_eq!(status("files.list", json!({ "id": shown })).await, StatusCode::OK);
    assert_eq!(status("files.list", json!({ "id": hidden })).await, StatusCode::FORBIDDEN);
    assert_eq!(status("files.list", json!({ "id": [hidden] })).await, StatusCode::FORBIDDEN);
    assert_eq!(status("location.change", json!({ "id": shown, "form": {} })).await, StatusCode::FORBIDDEN);
    assert_eq!(status("location.add", json!({ "form": {} })).await, StatusCode::FORBIDDEN);
    let path = format!("/api/files/{hidden}/2");
    let answer = send(&cloud.app, request(Method::GET, &path, Some(&cloud.cookie), "")).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
    let engine = cloud.app.engine.clone();
    assert!(chosen(&engine, &["Nobody".to_owned()]).is_err());
    drop(engine);
    cloud.end().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_certificate_of_its_own_encrypts_everything() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio_rustls::rustls::{ClientConfig, RootCertStore, pki_types::ServerName};

    let dir = tempfile::tempdir().unwrap();
    let made = rcgen::generate_simple_self_signed(["files.example.ch".to_owned()]).unwrap();
    let (chain, key) = (dir.path().join("cert.pem"), dir.path().join("key.pem"));
    std::fs::write(&chain, made.cert.pem()).unwrap();
    std::fs::write(&key, made.signing_key.serialize_pem()).unwrap();
    let options = Options { certificate: Some((chain, key)), ..public(dir.path()) };
    let server = Server::bind(Arc::new(Engine::with_examples().unwrap()), options).await.unwrap();
    assert_eq!(server.address(), "https://files.example.ch");
    let (port, (stop, stopped)) = (server.port, tokio::sync::oneshot::channel::<()>());
    let running = tokio::spawn(server.run(async { drop(stopped.await) }));

    // Somebody who never says hello does not keep the others waiting, and has not every place either.
    let mut silent = Vec::new();
    for _ in 1..door::FROM_ONE {
        silent.push(tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap());
    }
    let mut trusted = RootCertStore::empty();
    trusted.add(made.cert.der().clone()).unwrap();
    let provider = Arc::new(tokio_rustls::rustls::crypto::aws_lc_rs::default_provider());
    let config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_root_certificates(trusted)
        .with_no_client_auth();
    let stream = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let name = ServerName::try_from("files.example.ch").unwrap();
    let mut stream = tokio_rustls::TlsConnector::from(Arc::new(config)).connect(name, stream).await.unwrap();
    let ask = "GET /api/session HTTP/1.1\r\nHost: files.example.ch\r\nConnection: close\r\n\r\n";
    stream.write_all(ask.as_bytes()).await.unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer).await;
    assert!(answer.starts_with("HTTP/1.1 200") && answer.contains(r#""password":true"#), "{answer}");

    let mut plain = tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    plain.write_all(ask.as_bytes()).await.unwrap();
    let mut answer = Vec::new();
    let _ = plain.read_to_end(&mut answer).await;
    assert!(!answer.starts_with(b"HTTP"), "without encryption, there is no answer");
    stop.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(8), running).await.unwrap().unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn one_computer_does_not_take_every_place() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let server = Server::bind(Arc::new(Engine::with_examples().unwrap()), Options::local(0)).await.unwrap();
    let (port, (stop, stopped)) = (server.port, tokio::sync::oneshot::channel::<()>());
    let running = tokio::spawn(server.run(async { drop(stopped.await) }));
    let knock = async || tokio::net::TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let ask = async |stream: &mut tokio::net::TcpStream| {
        let ask = "GET /api/session HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n";
        let mut answer = Vec::new();
        let _ = stream.write_all(ask.as_bytes()).await;
        let _ = stream.read_to_end(&mut answer).await;
        answer.starts_with(b"HTTP/1.1 200")
    };
    let mut silent = Vec::new();
    for _ in 0..door::FROM_ONE {
        silent.push(knock().await);
    }
    assert!(!ask(&mut knock().await).await, "there is no place left for this address");
    assert!(ask(&mut silent[0]).await, "whoever is in stays in");
    // The place is free as soon as somebody leaves.
    silent.truncate(door::FROM_ONE / 2);
    for _ in 0..100 {
        if ask(&mut knock().await).await {
            stop.send(()).unwrap();
            drop(silent);
            return tokio::time::timeout(Duration::from_secs(8), running).await.unwrap().unwrap().unwrap();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("the places stay taken");
}

#[tokio::test(start_paused = true)]
async fn nobody_takes_all_day_for_a_password() {
    let app = examples(Options::local(0));
    let never = Body::from_stream(futures_util::stream::pending::<io::Result<Bytes>>());
    let answer = send(&app, request(Method::POST, "/api/session", None, never)).await;
    assert_eq!(answer.status(), StatusCode::REQUEST_TIMEOUT);
}

#[tokio::test]
async fn only_an_address_of_its_own_stays_with_https() {
    let dir = tempfile::tempdir().unwrap();
    let about = async |app: &App, ask| send(app, ask).await.headers().get("strict-transport-security").cloned();
    let app = examples(public(dir.path()));
    let ask = || request(Method::GET, "/api/session", None, "");
    assert!(about(&app, outside(ask(), "192.0.2.1")).await.is_some());
    assert!(about(&examples(Options::local(0)), ask()).await.is_none());
}
