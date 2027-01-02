//! The functions for Swift. Each of them waits until it is done, because the system calls them on threads that may
//! wait.

use std::{
    path::PathBuf,
    sync::{Arc, LazyLock},
};

use mountli_files::{Answer, Files, Never, Options, Wish};
use mountli_storage::{Error, Secrets, Storage, Target};
use tokio::{
    runtime::Runtime,
    sync::{Notify, watch},
};

use crate::{Ask, Call, Desk, Item, News, Refusal, Reply, ask::answer};

/// Two threads are enough for the network, and each of them costs memory. An extension on the iPhone has 20 MB.
static RUNTIME: LazyLock<Runtime> = LazyLock::new(|| {
    let mut runtime = tokio::runtime::Builder::new_multi_thread();
    runtime.worker_threads(2).thread_stack_size(512 * 1024).enable_all().build().expect("a system with threads")
});

/// Lets somebody else take a question back.
#[derive(Default, uniffi::Object)]
pub struct Transfer {
    call: Call,
    wake: Notify,
}

#[uniffi::export]
impl Transfer {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    pub fn cancel(&self) {
        self.call.cancel();
        self.wake.notify_one();
    }
}

/// Hears how many bytes have arrived so far.
#[uniffi::export(callback_interface)]
pub trait Listener: Send + Sync {
    fn arrived(&self, bytes: u64);
}

#[derive(uniffi::Object)]
pub struct Location(Side);

enum Side {
    App(Desk),
    /// The other one says that no question may take any longer.
    Here(Files, watch::Sender<bool>),
}

#[uniffi::export]
impl Location {
    /// The app has the files, as on the Mac.
    #[uniffi::constructor]
    pub fn in_app(socket: String, location: String) -> Arc<Self> {
        Arc::new(Self(Side::App(Desk { socket: PathBuf::from(socket), location })))
    }

    /// The extension has the files itself, as on the iPhone. `target` and `secrets` are what the app has stored.
    #[uniffi::constructor]
    pub fn here(
        folder: String,
        target: String,
        secrets: String,
        read_only: bool,
        never: Vec<String>,
        save_money: bool,
    ) -> Result<Arc<Self>, Refusal> {
        let wrong = |error: serde_json::Error| Refusal::new("here", error);
        let target: Target = serde_json::from_str(&target).map_err(wrong)?;
        let secrets: Secrets = serde_json::from_str(&secrets).map_err(wrong)?;
        let costly = save_money.then(crate::costly);
        let never = Never::new(never);
        let options = Options { limit: 0, read_only, never, system_keeps: true, costly, ..Options::default() };
        let _inside = RUNTIME.enter();
        let storage = Storage::new(&target, &secrets)?;
        // After a change of the settings, the last answers of the one before may take a moment.
        for _ in 0..60 {
            match Files::open(folder.as_ref(), storage.clone(), options.clone()) {
                Err(Error::Here(why)) if why == Files::IN_USE => {
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                files => return Ok(Arc::new(Self(Side::Here(files?, watch::Sender::new(false))))),
            }
        }
        Err(Refusal::new("here", Files::IN_USE))
    }

    /// What the window of Mountli wants to know or to change, as JSON, and the answer to it.
    pub fn window(&self, wish: Vec<u8>) -> Vec<u8> {
        let answer: Result<Answer, Error> = match (&self.0, serde_json::from_slice::<Wish>(&wish)) {
            (Side::Here(files, ended), Ok(wish)) => RUNTIME.block_on(async {
                let mut ended = ended.subscribe();
                tokio::select! {
                    answer = files.answer(wish) => answer,
                    _ = ended.wait_for(|ended| *ended) => {
                        Err(Error::Unreachable("the settings have just changed".to_owned()))
                    }
                }
            }),
            _ => Err(Error::Here(unexpected().to_string())),
        };
        serde_json::to_vec(&answer).unwrap_or_default()
    }

    /// The settings have changed, or the location is gone. Photos can be on their way for an hour, and nobody else can
    /// open the files before they let go.
    pub fn end(&self) {
        if let Side::Here(_, ended) = &self.0 {
            ended.send_replace(true);
        }
    }

    pub fn about(&self, id: u64) -> Result<Item, Refusal> {
        self.item(Ask::About { id })
    }

    pub fn list(&self, folder: u64) -> Result<Vec<Item>, Refusal> {
        match self.ask(Ask::List { folder }, None, None)? {
            Reply::Items(items) => Ok(items),
            _ => Err(unexpected()),
        }
    }

    pub fn latest(&self) -> Result<u64, Refusal> {
        match self.ask(Ask::Latest, None, None)? {
            Reply::Number(number) => Ok(number),
            _ => Err(unexpected()),
        }
    }

    pub fn news(&self, since: u64) -> Result<Option<News>, Refusal> {
        match self.ask(Ask::News { since }, None, None)? {
            Reply::News(news) => Ok(news),
            _ => Err(unexpected()),
        }
    }

    pub fn fetch(
        &self,
        id: u64,
        start: u64,
        end: u64,
        to: String,
        transfer: Arc<Transfer>,
        listener: Box<dyn Listener>,
    ) -> Result<Item, Refusal> {
        let ask = Ask::Fetch { id, start, end, to: to.into() };
        match self.ask(ask, Some(&transfer), Some(&*listener))? {
            Reply::Item(item) => Ok(item),
            _ => Err(unexpected()),
        }
    }

    pub fn create_folder(&self, folder: u64, name: String) -> Result<Item, Refusal> {
        self.item(Ask::CreateFolder { folder, name })
    }

    pub fn create(&self, folder: u64, name: String, from: String, modified: u64) -> Result<Item, Refusal> {
        self.item(Ask::Create { folder, name, from: from.into(), modified })
    }

    /// Everything that is given is changed. `edition` is the content that the system knows.
    pub fn change(
        &self,
        id: u64,
        edition: u64,
        folder: Option<u64>,
        name: Option<String>,
        from: Option<String>,
        modified: Option<u64>,
    ) -> Result<Item, Refusal> {
        self.item(Ask::Change { id, edition, folder, name, from: from.map(PathBuf::from), modified })
    }

    pub fn delete(&self, id: u64, edition: u64, all: bool) -> Result<(), Refusal> {
        self.ask(Ask::Delete { id, edition, all }, None, None).map(|_| ())
    }

    /// The iPhone ends the extension when it likes. Waits up to `seconds` until the server has every change.
    pub fn settle(&self, seconds: u64) -> bool {
        match &self.0 {
            Side::App(_) => true,
            Side::Here(files, _) => {
                files.wake();
                let limit = std::time::Duration::from_secs(seconds);
                RUNTIME.block_on(async { matches!(tokio::time::timeout(limit, files.finished()).await, Ok(Ok(()))) })
            }
        }
    }
}

impl Location {
    fn item(&self, ask: Ask) -> Result<Item, Refusal> {
        match self.ask(ask, None, None)? {
            Reply::Item(item) => Ok(item),
            _ => Err(unexpected()),
        }
    }

    fn ask(&self, ask: Ask, transfer: Option<&Transfer>, listener: Option<&dyn Listener>) -> Result<Reply, Refusal> {
        let arrived = |bytes| {
            if let Some(listener) = listener {
                listener.arrived(bytes);
            }
        };
        match &self.0 {
            Side::App(desk) => {
                let call = Call::default();
                desk.ask(ask, transfer.map_or(&call, |transfer| &transfer.call), arrived)
            }
            Side::Here(files, _) => RUNTIME.block_on(async {
                let sum = std::sync::atomic::AtomicU64::new(0);
                let count = |bytes| arrived(sum.fetch_add(bytes, std::sync::atomic::Ordering::Relaxed) + bytes);
                let cancelled = async {
                    match transfer {
                        Some(transfer) => transfer.wake.notified().await,
                        None => std::future::pending().await,
                    }
                };
                tokio::select! {
                    reply = answer(files, ask, count) => reply,
                    () = cancelled => Err(Refusal::new("cancelled", "this was cancelled")),
                }
            }),
        }
    }
}

fn unexpected() -> Refusal {
    Refusal::new("question", "the app and its extension have different versions")
}

#[cfg(test)]
mod tests {
    use std::{
        thread,
        time::{Duration, Instant, SystemTime},
    };

    use mountli_files::Photo;
    use mountli_storage::Provider;
    use mountli_testserver::TestServer;
    use serde_json::json;

    use super::*;

    /// The server says nothing, so these photos would be on their way for minutes.
    #[test]
    fn a_change_of_the_settings_does_not_wait_for_photos() {
        let _inside = RUNTIME.enter();
        let (server, dir) = (RUNTIME.block_on(async { TestServer::empty().unwrap() }), tempfile::tempdir().unwrap());
        let target = json!(Target::new(Provider::WebDav, &[("address", &server.address())])).to_string();
        let secrets = json!(Secrets::default()).to_string();
        let folder = dir.path().join("files").to_string_lossy().into_owned();
        let open = || Location::here(folder.clone(), target.clone(), secrets.clone(), false, Vec::new(), false);
        let first = open().unwrap();
        first.list(Files::ROOT).unwrap();
        server.control.fall_silent();
        let copy = dir.path().join("copy");
        std::fs::write(&copy, "the sea").unwrap();
        let photo = Photo { name: "1.jpg".into(), size: 7, taken: SystemTime::now(), month: "2027/01".into(), copy };
        let wish = serde_json::to_vec(&Wish::Photos { folder: "Photos".into(), photos: vec![photo] }).unwrap();
        let asked = first.clone();
        let answer = thread::spawn(move || asked.window(wish));
        thread::sleep(Duration::from_millis(500));
        assert!(!answer.is_finished());
        let start = Instant::now();
        first.end();
        drop(first);
        assert!(String::from_utf8(answer.join().unwrap()).unwrap().contains("Unreachable"));
        open().unwrap();
        assert!(start.elapsed() < Duration::from_secs(3));
    }
}
