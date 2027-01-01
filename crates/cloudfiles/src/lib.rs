//! Shows a location as a folder on Windows, through the Cloud Files interface that OneDrive uses.
//!
//! Windows keeps the folder itself, with entries that have a name and a size but no content. When a program reads such
//! a file, Windows asks for its content and keeps it. What programs write is first only in the folder. Mountli then
//! takes it over, and sends it to the server.

#![cfg(windows)]

mod disk;
mod filter;
mod index;
mod keeper;
mod memory;
mod native;

use std::{
    fs, io,
    path::{Path, PathBuf, absolute},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        mpsc::{self, Sender},
    },
    thread::{self, JoinHandle},
};

use cloud_filter::root::{
    Connection, HydrationType, PopulationType, SecurityId, Session, SyncRootId, SyncRootIdBuilder, SyncRootInfo,
};
use mountli_files::{Change, Files};
use tokio::{
    runtime::Handle,
    sync::{broadcast::error::RecvError, watch},
    task::AbortHandle,
};

use filter::Filter;
use index::Index;
use keeper::{Event, Keeper};
use memory::Memory;

const PROVIDER: &str = "Mountli";
/// Longer paths need another form.
const LONGEST_PATH: usize = 240;

/// What the answers to Windows and the comparison both need.
#[derive(Clone)]
struct Shared {
    root: Arc<Path>,
    index: Arc<Mutex<Index>>,
    /// Whether the folder ends now.
    end: watch::Sender<bool>,
}

impl Shared {
    fn index(&self) -> MutexGuard<'_, Index> {
        self.index.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn inside(&self, path: &Path) -> Option<PathBuf> {
        filter::inside(&self.root, path)
    }

    /// The whole path of something in the folder.
    fn at(&self, path: &Path) -> PathBuf {
        if path.as_os_str().is_empty() {
            return self.root.to_path_buf();
        }
        let whole = self.root.join(path);
        if whole.as_os_str().len() < LONGEST_PATH { whole } else { Path::new(r"\\?\").join(whole) }
    }
}

/// The folder is connected until this ends. It stays after that, as with every program of this kind, and works again
/// with the next `Mount`. What happens in it until then is found out at that time.
pub struct Mount {
    connection: Option<Connection<Filter>>,
    events: Sender<Event>,
    end: watch::Sender<bool>,
    keeper: Option<JoinHandle<()>>,
    listener: AbortHandle,
}

impl Mount {
    pub fn new(files: Files, name: &str, folder: &Path, runtime: Handle) -> io::Result<Self> {
        let folder = absolute(folder)?;
        fs::create_dir_all(&folder)?;
        // Windows always uses this path, also if the folder was opened with a short name.
        let root = real(&folder)?;
        let memory = match registered(&folder)? {
            // What is written in the folder only makes sense together with its data.
            Some(true) => Memory::read(files.dir(), &root)
                .ok_or_else(|| io::Error::other("This folder belongs to another location. Choose an empty one."))?,
            Some(false) => return Err(io::Error::other("This folder already belongs to another cloud program.")),
            None => {
                register(&folder, name, files.dir())?;
                let memory = Memory::default();
                if let Err(error) = memory.write(files.dir(), &root) {
                    let _ = id(&folder)?.unregister();
                    return Err(error);
                }
                memory
            }
        };
        files.shown_at(root.clone());
        let shared = Shared { root: root.clone().into(), index: Arc::default(), end: watch::Sender::new(false) };
        let (events, arrived) = mpsc::channel();
        let keeper = Keeper::new(files.clone(), runtime.clone(), shared.clone(), arrived, memory);
        let listener = runtime.spawn(listen(files.clone(), events.clone())).abort_handle();
        let end = shared.end.clone();
        let filter = Filter { files, runtime, shared, events: events.clone() };
        let connection = Session::new()
            .connect(&root, filter)
            .map_err(|error| io::Error::other(format!("Windows does not connect the folder: {error}")))?;
        let keeper = thread::Builder::new().name("folder".to_owned()).spawn(|| keeper.run())?;
        Ok(Self { connection: Some(connection), events, end, keeper: Some(keeper), listener })
    }

    pub fn end(mut self) -> io::Result<()> {
        self.stop();
        Ok(())
    }

    fn stop(&mut self) {
        self.listener.abort();
        self.end.send_replace(true);
        let _ = self.events.send(Event::End);
        if let Some(keeper) = self.keeper.take() {
            let _ = keeper.join();
        }
        self.connection = None;
    }
}

impl Drop for Mount {
    fn drop(&mut self) {
        self.stop();
    }
}

async fn listen(files: Files, events: Sender<Event>) {
    let mut changes = files.changes();
    // What happened before somebody listened.
    let _ = events.send(Event::News);
    loop {
        let event = match changes.recv().await {
            Ok(Change::Free { id }) => Event::Free(id),
            Ok(_) | Err(RecvError::Lagged(_)) => Event::News,
            Err(RecvError::Closed) => return,
        };
        if events.send(event).is_err() {
            return;
        }
    }
}

/// Takes the folder away from Windows again, with everything in it that the server has. What only exists here stays
/// behind as ordinary files.
pub fn remove(folder: &Path) -> io::Result<()> {
    let folder = absolute(folder)?;
    if registered(&folder)? == Some(true) {
        let root = real(&folder)?;
        if let Err(error) = keeper::sweep_inside(&root, &|_| true) {
            tracing::warn!("something stays in the folder: {error}");
        }
        id(&folder)?.unregister()?;
    }
    // Only goes if it is empty, and that is all that is wanted.
    let _ = fs::remove_dir(&folder);
    Ok(())
}

/// All folders of Mountli in this one, each with the folder that has the data of its location.
pub fn all(above: &Path) -> Vec<(PathBuf, PathBuf)> {
    let folders = fs::read_dir(above).into_iter().flatten().flatten().map(|folder| folder.path());
    let data = |folder: &Path| {
        let root = disk::root(folder).ok()??;
        (root.provider == PROVIDER).then(|| PathBuf::from(String::from_utf8_lossy(&root.blob).into_owned()))
    };
    folders.filter_map(|folder| data(&folder).map(|data| (folder, data))).collect()
}

/// Whether Windows knows this folder, and whether it is one of Mountli's.
fn registered(folder: &Path) -> io::Result<Option<bool>> {
    Ok(disk::root(folder)?.map(|root| root.provider == PROVIDER))
}

/// The path without short names, in the form that programs use.
fn real(folder: &Path) -> io::Result<PathBuf> {
    let path = fs::canonicalize(folder)?;
    let text = path.to_string_lossy();
    Ok(text
        .strip_prefix(r"\\?\")
        .filter(|rest| rest.as_bytes().get(1) == Some(&b':'))
        .map_or(path.clone(), PathBuf::from))
}

fn id(folder: &Path) -> io::Result<SyncRootId> {
    let user = SecurityId::current_user()?;
    Ok(SyncRootIdBuilder::new(PROVIDER).user_security_id(user).account_name(account(folder)).build())
}

fn register(folder: &Path, name: &str, data: &Path) -> io::Result<()> {
    // Windows would mix what is there with what is on the server.
    if fs::read_dir(folder)?.next().is_some() {
        return Err(io::Error::new(io::ErrorKind::DirectoryNotEmpty, "The folder must be empty."));
    }
    let info = SyncRootInfo::default()
        .with_display_name(name)
        .with_icon(r"%SystemRoot%\system32\imageres.dll,-1043")
        .with_version(env!("CARGO_PKG_VERSION"))
        // To find out later which location it belongs to.
        .with_blob(fs::canonicalize(data)?.to_string_lossy().as_bytes())
        .with_allow_pinning(true)
        // A program gets the first byte of a file when all of it is here. `Progressive` would hand over each part at
        // once, but then most programs cannot copy a file (error 379), and the process of a Mountli that is ended
        // during a transfer does not disappear.
        .with_hydration_type(HydrationType::Full)
        .with_population_type(PopulationType::Full)
        .with_path(folder)?;
    id(folder)?.register(info).map_err(|error| io::Error::other(format!("Windows does not accept the folder: {error}")))
}

/// Windows wants a name for each folder that stays the same, and that contains no `!`.
fn account(folder: &Path) -> String {
    let path = folder.to_string_lossy().to_lowercase();
    let sum =
        path.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |sum, byte| (sum ^ u64::from(byte)).wrapping_mul(0x100_0000_01b3));
    format!("{sum:016x}")
}
