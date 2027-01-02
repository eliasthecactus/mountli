//! For systems that come and ask for files, as Android does through its documents provider. There, a location is not a
//! folder but an entry in a list, and the system wants to hear when something is different.

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError},
};

use mountli_engine::system::{Setup, Shown, System};
use mountli_files::{Change, Files, Handle};
use tokio::{
    runtime,
    sync::{
        broadcast::{Receiver, Sender, channel, error::RecvError},
        watch,
    },
    task::JoinHandle,
};

/// One location that the system can see.
pub struct Place {
    pub id: String,
    pub name: String,
    pub read_only: bool,
    pub files: Files,
    pub runtime: runtime::Handle,
    /// What programs have open. It ends together with the location, otherwise that could not start again.
    pub open: Mutex<HashMap<u64, Arc<Handle>>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum News {
    /// There is another location, or one less.
    Places,
    /// Something happened in this location. Without a change, so much that nobody has counted it.
    Inside(String, Option<Change>),
}

/// All locations that are running.
#[derive(Clone)]
pub struct Documents(Arc<List>);

struct List {
    places: Mutex<BTreeMap<String, Arc<Place>>>,
    news: Sender<News>,
    /// Whether the network costs money at the moment.
    costly: watch::Sender<bool>,
}

/// The one list of this process.
pub static DOCUMENTS: LazyLock<Documents> = LazyLock::new(Documents::default);

impl Default for Documents {
    fn default() -> Self {
        // As long as Android has not said anything, a phone is careful.
        let costly = watch::channel(cfg!(target_os = "android")).0;
        Self(Arc::new(List { places: Mutex::default(), news: channel(1_024).0, costly }))
    }
}

impl Documents {
    fn list(&self) -> MutexGuard<'_, BTreeMap<String, Arc<Place>>> {
        self.0.places.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn all(&self) -> Vec<Arc<Place>> {
        self.list().values().cloned().collect()
    }

    pub fn get(&self, id: &str) -> Option<Arc<Place>> {
        self.list().get(id).cloned()
    }

    pub fn news(&self) -> Receiver<News> {
        self.0.news.subscribe()
    }

    pub fn network(&self, costly: bool) {
        self.0.costly.send_if_modified(|known| std::mem::replace(known, costly) != costly);
    }

    pub fn tell(&self, news: News) {
        // Nobody has to listen.
        let _ = self.0.news.send(news);
    }
}

impl System for Documents {
    fn has_photos(&self) -> bool {
        true
    }

    fn costly(&self) -> Option<watch::Receiver<bool>> {
        Some(self.0.costly.subscribe())
    }

    fn show(&self, setup: Setup<'_>, runtime: &runtime::Handle) -> Result<Box<dyn Shown>, String> {
        let files = setup.files;
        let (documents, id, mut changes) = (self.clone(), setup.id.to_owned(), files.changes());
        let listener = runtime.spawn(async move {
            loop {
                let change = match changes.recv().await {
                    Ok(change) => Some(change),
                    Err(RecvError::Lagged(_)) => None,
                    Err(RecvError::Closed) => return,
                };
                documents.tell(News::Inside(id.clone(), change));
            }
        });
        let place = Place {
            id: setup.id.to_owned(),
            name: setup.name.to_owned(),
            read_only: setup.read_only,
            files,
            runtime: runtime.clone(),
            open: Mutex::default(),
        };
        self.list().insert(place.id.clone(), Arc::new(place));
        self.tell(News::Places);
        Ok(Box::new(Listed { documents: self.clone(), id: setup.id.to_owned(), listener }))
    }
}

struct Listed {
    documents: Documents,
    id: String,
    listener: JoinHandle<()>,
}

impl Shown for Listed {
    fn folder(&self) -> Option<PathBuf> {
        None
    }

    fn end(self: Box<Self>) -> Result<(), String> {
        self.listener.abort();
        self.documents.list().remove(&self.id);
        self.documents.tell(News::Places);
        Ok(())
    }
}
