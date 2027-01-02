//! Logins through the browser, from the first click until a location uses them.
//!
//! The interface gets a number and an address to open. What comes out of the login stays here under that number and is
//! never shown to anybody. Every login ends by itself.

use std::{
    collections::{BTreeMap, HashMap},
    net::Ipv4Addr,
    pin::Pin,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

use mountli_storage::{
    Provider, Secrets, Target,
    nextcloud::{Allowed, Visit},
    oauth::{Access, Attempt, Heard, Keeper, Service},
};
use serde::Serialize;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    runtime::Runtime,
    sync::mpsc,
    task::{JoinHandle, JoinSet},
    time::{sleep, timeout},
};

use crate::{Error, Problem, Result};

/// How long a person has for the page in the browser.
const LASTS: Duration = Duration::from_secs(10 * 60);
/// How long a finished login waits for the rest of the form.
const WAITS: Duration = Duration::from_secs(30 * 60);
/// How often a Nextcloud is asked.
const PULSE: Duration = Duration::from_secs(1);
/// A browser sends its request at once.
const MOMENT: Duration = Duration::from_secs(10);
/// Nobody needs more room for one address and the usual headers of a browser.
const HEAD: usize = 32 * 1024;
/// More connections than any browser opens.
const VISITORS: usize = 32;

const SERVICES: [Provider; 3] = [Provider::Dropbox, Provider::GoogleDrive, Provider::OneDrive];

/// What a login adds to a location.
#[derive(Clone, Default)]
pub struct Known {
    pub options: BTreeMap<String, String>,
    pub secrets: Secrets,
}

enum State {
    Waiting,
    Done(Known),
    Failed(Problem),
}

struct Login {
    provider: Provider,
    address: String,
    state: State,
    task: Option<JoinHandle<()>>,
}

type Open = Arc<Mutex<HashMap<String, Login>>>;
type Work = Pin<Box<dyn Future<Output = Result<Known>> + Send>>;

pub struct Logins {
    open: Open,
    services: HashMap<Provider, Service>,
    /// The browser runs on the same computer, so a page in it can lead back to Mountli.
    pub browser: bool,
    pub lasts: Duration,
}

/// What the interface hears about a login.
#[derive(Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase", tag = "state")]
pub enum Progress {
    Waiting,
    Done { user: Option<String> },
    Failed { problem: Problem },
}

fn lock(open: &Open) -> std::sync::MutexGuard<'_, HashMap<String, Login>> {
    open.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Logins {
    pub fn new() -> Self {
        let services = SERVICES.into_iter().filter_map(|provider| Some((provider, Service::of(provider)?))).collect();
        Self { open: Open::default(), services, browser: false, lasts: LASTS }
    }

    #[cfg(test)]
    pub fn imitate(&mut self, address: &str) {
        for service in self.services.values_mut() {
            service.page = format!("{address}/page");
            service.keys = format!("{address}/keys");
            service.files = Some(address.to_owned());
            service.client.clear();
            // Tests run next to each other.
            service.port = 0;
        }
    }

    /// The services with which Mountli itself is registered.
    pub fn known(&self) -> Vec<Provider> {
        let registered =
            |provider: &Provider| self.services.get(provider).is_some_and(|known| !known.client.is_empty());
        SERVICES.into_iter().filter(registered).collect()
    }

    /// Answers with a number, and with the address of the page that a person has to open.
    pub fn begin(&self, runtime: &Runtime, target: &Target, secrets: &Secrets) -> Result<(String, String)> {
        let provider = target.provider;
        let mut number = [0; 16];
        getrandom::fill(&mut number).map_err(|error| Error::System(error.to_string()))?;
        let number: String = number.iter().map(|byte| format!("{byte:02x}")).collect();
        let _inside = runtime.enter();
        let (address, work): (_, Work) = match self.services.get(&provider) {
            Some(_) if !self.browser => return Err(Error::OtherBrowser),
            Some(service) => {
                self.make_room(runtime, provider);
                let (client, secret) = match target.get("client") {
                    "" => (service.client.as_str(), service.secret.as_str()),
                    own => (own, secrets.get("client")),
                };
                if client.is_empty() {
                    let missing = "Mountli is not registered with this service yet, so it needs your own client ID";
                    return Err(mountli_storage::Error::Address(missing.to_owned()).into());
                }
                let listener = runtime
                    .block_on(TcpListener::bind((Ipv4Addr::LOCALHOST, service.port)))
                    .map_err(|_| Error::Port(service.port))?;
                let port = listener.local_addr().map_err(|_| Error::Port(service.port))?.port();
                let attempt = Arc::new(Attempt::new(service.clone().for_target(target), client, secret, port)?);
                let options = BTreeMap::from([("client".to_owned(), client.to_owned())]);
                let address = attempt.address()?;
                let work = async move {
                    let code = wait_for_the_browser(listener, &attempt).await?;
                    Ok(Known { options, secrets: attempt.trade(&code).await? })
                };
                (address, Box::pin(work))
            }
            None if provider == Provider::WebDav => {
                let visit = runtime.block_on(Visit::start(target.get("address")))?;
                (visit.address().to_owned(), Box::pin(wait_for_the_server(visit)))
            }
            None => return Err(Error::Unknown),
        };
        let login = Login { provider, address: address.clone(), state: State::Waiting, task: None };
        lock(&self.open).insert(number.clone(), login);
        let task = runtime.spawn(finish(self.open.clone(), number.clone(), self.lasts, work));
        if let Some(login) = lock(&self.open).get_mut(&number) {
            login.task = Some(task);
        }
        Ok((number, address))
    }

    /// Two logins with the same service would want the same port.
    fn make_room(&self, runtime: &Runtime, provider: Provider) {
        let mut open = lock(&self.open);
        let old = |login: &Login| login.provider == provider && matches!(login.state, State::Waiting);
        let numbers: Vec<_> = open.iter().filter(|(_, login)| old(login)).map(|(number, _)| number.clone()).collect();
        let old: Vec<_> = numbers.iter().filter_map(|number| open.remove(number)?.task).collect();
        drop(open);
        for task in old {
            task.abort();
            let _ = runtime.block_on(task);
        }
    }

    pub fn state(&self, number: &str) -> Result<Progress> {
        match &lock(&self.open).get(number).ok_or(Error::Over)?.state {
            State::Waiting => Ok(Progress::Waiting),
            State::Done(known) => Ok(Progress::Done { user: known.options.get("user").cloned() }),
            State::Failed(problem) => Ok(Progress::Failed { problem: problem.clone() }),
        }
    }

    /// The page of a login that is still waiting.
    pub fn address(&self, number: &str) -> Result<String> {
        let open = lock(&self.open);
        let login = open.get(number).filter(|login| matches!(login.state, State::Waiting));
        Ok(login.ok_or(Error::Over)?.address.clone())
    }

    /// What came out of a login, for a location of this kind.
    pub fn result(&self, number: &str, provider: Provider) -> Result<Known> {
        match lock(&self.open).get(number) {
            Some(Login { provider: same, state: State::Done(known), .. }) if *same == provider => Ok(known.clone()),
            _ => Err(Error::Over),
        }
    }

    /// Ends a login. What nobody used is given back, as far as the server takes it.
    pub fn cancel(&self, runtime: &Runtime, number: &str) {
        let Some(login) = lock(&self.open).remove(number) else { return };
        if let Some(task) = login.task {
            task.abort();
        }
        if let (Provider::WebDav, State::Done(known)) = (login.provider, login.state)
            && let Some(allowed) = allowed(known)
        {
            runtime.spawn(async move { allowed.give_back().await });
        }
    }

    /// A location has it now.
    pub fn used(&self, number: &str) {
        if let Some(task) = lock(&self.open).remove(number).and_then(|login| login.task) {
            task.abort();
        }
    }

    /// For a storage that tries a login before a location has it.
    pub fn access(&self, provider: Provider, number: &str) -> Access {
        self.kept_by(provider, Arc::new(Unused { open: self.open.clone(), number: number.to_owned() }))
    }

    pub fn kept_by(&self, provider: Provider, keeper: Arc<dyn Keeper>) -> Access {
        Access { keeper: Some(keeper), service: self.services.get(&provider).cloned(), ..Access::default() }
    }
}

/// A login that is not in the vault yet.
struct Unused {
    open: Open,
    number: String,
}

impl Keeper for Unused {
    fn latest(&self) -> Option<String> {
        match &lock(&self.open).get(&self.number)?.state {
            State::Done(known) => Some(known.secrets.get("refresh").to_owned()),
            _ => None,
        }
    }

    fn replace(&self, old: &str, new: &str) -> bool {
        match lock(&self.open).get_mut(&self.number) {
            Some(Login { state: State::Done(known), .. }) => renew(&mut known.secrets, old, new),
            _ => false,
        }
    }
}

/// Puts a new lasting key in the place of the old one. Somebody may have signed in again in the meantime, and that
/// login must not be lost.
pub fn renew(secrets: &mut Secrets, old: &str, new: &str) -> bool {
    let same = !old.is_empty() && secrets.get("refresh") == old;
    if same {
        secrets.0.insert("refresh".to_owned(), new.to_owned());
    }
    same
}

/// What the server has handed out, if it is complete.
fn allowed(Known { mut options, mut secrets }: Known) -> Option<Allowed> {
    let (address, user) = (options.remove("address")?, options.remove("user")?);
    Some(Allowed { address, user, password: secrets.0.remove("password")? })
}

/// Writes down how a login ended, and forgets it if nobody comes back for it.
async fn finish(open: Open, number: String, lasts: Duration, work: Work) {
    let state = match timeout(lasts, work).await {
        Ok(Ok(known)) => State::Done(known),
        Ok(Err(error)) => State::Failed(Problem::from(&error)),
        Err(_) => State::Failed(Problem::from(&Error::Late)),
    };
    if let Some(login) = lock(&open).get_mut(&number) {
        login.state = state;
    }
    sleep(WAITS).await;
    lock(&open).remove(&number);
}

/// The server is asked until somebody has confirmed the login there. A connection that breaks in between is no reason
/// to give up.
async fn wait_for_the_server(visit: Visit) -> Result<Known> {
    loop {
        sleep(PULSE).await;
        if let Ok(Some(Allowed { address, user, password })) = visit.ask().await {
            let options = BTreeMap::from([("address".to_owned(), address), ("user".to_owned(), user)]);
            return Ok(Known { options, secrets: Secrets::password(&password) });
        }
    }
}

/// Listens until the browser brings the one answer that belongs to this login. Everything else gets a page that says
/// nothing, and changes nothing.
async fn wait_for_the_browser(listener: TcpListener, attempt: &Arc<Attempt>) -> Result<String> {
    let (tell, mut answers) = mpsc::channel(1);
    let mut visitors = JoinSet::new();
    loop {
        tokio::select! {
            Some(answer) = answers.recv() => return match answer {
                Heard::Code(code) => Ok(code),
                Heard::Declined | Heard::Nothing => Err(Error::Declined),
                Heard::Refused(why) => Err(mountli_storage::Error::Refused(why).into()),
            },
            Some(_) = visitors.join_next() => {}
            visitor = listener.accept(), if visitors.len() < VISITORS => match visitor {
                Ok((stream, _)) => {
                    visitors.spawn(timeout(MOMENT, greet(stream, attempt.clone(), tell.clone())));
                }
                Err(_) => sleep(Duration::from_millis(100)).await,
            },
        }
    }
}

async fn greet(mut stream: TcpStream, attempt: Arc<Attempt>, tell: mpsc::Sender<Heard>) {
    let mut head = Vec::new();
    while !head.windows(4).any(|end| end == b"\r\n\r\n") {
        let mut piece = [0; 2048];
        match stream.read(&mut piece).await {
            Ok(count) if count > 0 && head.len() < HEAD => head.extend_from_slice(&piece[..count]),
            _ => return,
        }
    }
    let line = head.split(|byte| *byte == b'\r').next().and_then(|line| std::str::from_utf8(line).ok());
    let heard = match line.unwrap_or_default().split(' ').collect::<Vec<_>>()[..] {
        ["GET", asked, _] => attempt.hear(asked),
        _ => Heard::Nothing,
    };
    let (status, title, text) = match heard {
        Heard::Code(_) => ("200 OK", "Signed in", "You can close this page and go back to Mountli."),
        Heard::Declined | Heard::Refused(_) => {
            ("200 OK", "Not signed in", "Mountli has no access. You can close this page and go back to Mountli.")
        }
        Heard::Nothing => ("404 Not Found", "Nothing here", "This page belongs to Mountli."),
    };
    let page = PAGE.replace("{title}", title).replace("{text}", text);
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\
         Cache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nX-Content-Type-Options: nosniff\r\n\
         Content-Security-Policy: default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'\r\n\r\n{page}",
        page.len()
    );
    let _ = stream.write_all(answer.as_bytes()).await;
    let _ = stream.shutdown().await;
    if heard != Heard::Nothing {
        let _ = tell.send(heard).await;
    }
}

const PAGE: &str = r#"<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width">
<title>Mountli</title>
<style>
  :root { color-scheme: light dark; font: 16px/1.5 system-ui, sans-serif }
  body { display: grid; place-content: center; min-height: 90vh; margin: 0 24px; text-align: center }
  h1 { margin: 0; font-size: 28px; line-height: 1.25 }
  p { margin: 8px 0 0 }
</style>
<h1>{title}</h1>
<p>{text}</p>
</html>
"#;
