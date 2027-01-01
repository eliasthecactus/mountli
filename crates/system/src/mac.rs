//! On the Mac, Finder shows the folders. Apple wants an extension for that, a small program of its own, which is part
//! of the app. It asks this process, see the crate `mountli-apple`.

// Every call into Apple's framework is unsafe by definition.
#![allow(unsafe_code)]

use std::{
    collections::HashMap,
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

use block2::{DynBlock, RcBlock};
use mountli_engine::system::{Setup, Shown, System};
use mountli_files::{Change, Files};
use objc2::{AnyThread, ClassType, msg_send, rc::Retained};
use objc2_file_provider::{
    NSFileProviderDomain, NSFileProviderDomainRemovalMode, NSFileProviderErrorCode, NSFileProviderErrorDomain,
    NSFileProviderManager, NSFileProviderManagerDisconnectionOptions, NSFileProviderRootContainerItemIdentifier,
    NSFileProviderWorkingSetContainerItemIdentifier,
};
use objc2_foundation::{NSArray, NSBundle, NSError, NSFileManager, NSString, NSURL, ns_string};
use tokio::{
    net::UnixListener,
    runtime::Handle,
    sync::{broadcast::error::RecvError, oneshot},
    task::{AbortHandle, JoinSet},
};

/// macOS is another program. It may be slow after the start of the computer, but it does answer.
const PATIENCE: Duration = Duration::from_secs(20);
/// Many changes come together. The system is told once.
const TOGETHER: Duration = Duration::from_millis(200);

/// How long to wait until the part of macOS that shows folders has started again.
const AGAIN: Duration = Duration::from_secs(1);

/// How often to ask whether somebody has switched the folder on.
const ASK_AGAIN: Duration = Duration::from_secs(2);

type Known = Arc<Mutex<HashMap<String, Files>>>;

pub struct Finder {
    /// The folder that the app and its extension share.
    shared: PathBuf,
    /// Two copies of Mountli with different data never touch each other's folders.
    place: String,
    known: Known,
    server: OnceLock<Result<(), String>>,
}

struct Folder {
    identifier: String,
    name: String,
    path: Arc<OnceLock<PathBuf>>,
    /// macOS shows a new kind of folder only after a person has allowed it.
    allowed: Arc<AtomicBool>,
    known: Known,
    /// Tells the system what is new. Ends together with this, because it holds the files.
    watch: AbortHandle,
}

impl Drop for Folder {
    fn drop(&mut self) {
        self.watch.abort();
        lock(&self.known).remove(&self.identifier);
    }
}

fn lock(known: &Known) -> MutexGuard<'_, HashMap<String, Files>> {
    known.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Finder {
    /// Only an app that was built together with the extension can show folders. A single program in a terminal cannot.
    pub fn new(data: &Path) -> Option<Self> {
        let group = NSBundle::mainBundle().objectForInfoDictionaryKey(ns_string!("MountliGroup"))?;
        let group = group.downcast::<NSString>().ok()?;
        let shared = NSFileManager::defaultManager().containerURLForSecurityApplicationGroupIdentifier(&group)?;
        let shared = PathBuf::from(shared.path()?.to_string());
        let data = fs::canonicalize(data).unwrap_or_else(|_| data.to_owned());
        // FNV-1a, because it has to be the same after every start.
        let number = data
            .as_os_str()
            .as_encoded_bytes()
            .iter()
            .fold(0x811c_9dc5_u32, |number, byte| (number ^ u32::from(*byte)).wrapping_mul(0x0100_0193));
        Some(Self { shared, place: format!("{number:08x}"), known: Known::default(), server: OnceLock::new() })
    }

    fn identifier(&self, id: &str) -> String {
        format!("{}-{id}", self.place)
    }

    /// The extension finds the socket by the first part of the name of its location.
    fn serve(&self, runtime: &Handle) -> Result<(), String> {
        let explain = |error: std::io::Error| format!("Finder cannot be connected: {error}");
        let exchange = self.shared.join("exchange").join(&self.place);
        let _ = fs::remove_dir_all(&exchange);
        fs::create_dir_all(&exchange).map_err(explain)?;
        let socket = self.shared.join(&self.place);
        // Left over from the last time. The data of Mountli belong to one process only, so nobody else is there.
        let _ = fs::remove_file(&socket);
        let _inside = runtime.enter();
        let listener = UnixListener::bind(&socket).map_err(explain)?;
        fs::set_permissions(&socket, fs::Permissions::from_mode(0o600)).map_err(explain)?;
        let known = self.known.clone();
        runtime.spawn(mountli_apple::serve(listener, move |identifier| lock(&known).get(identifier).cloned()));
        Ok(())
    }
}

impl System for Finder {
    fn keeps_files(&self) -> bool {
        true
    }

    fn show(&self, setup: Setup<'_>, runtime: &Handle) -> Result<Box<dyn Shown>, String> {
        self.server.get_or_init(|| self.serve(runtime)).clone()?;
        let identifier = self.identifier(setup.id);
        lock(&self.known).insert(identifier.clone(), setup.files.clone());
        let (own, name, files) = (identifier.clone(), setup.name.to_owned(), setup.files);
        let folder = Folder {
            identifier: identifier.clone(),
            name: name.clone(),
            path: Arc::default(),
            allowed: Arc::new(AtomicBool::new(true)),
            known: self.known.clone(),
            watch: runtime.spawn(async move { watch(&own, &name, &files).await }).abort_handle(),
        };
        let domain = domain(&identifier, setup.name);
        // SAFETY: the domain is valid, and the block stays alive until it was called.
        patiently(AGAIN, || {
            done(|block| unsafe { NSFileProviderManager::addDomain_completionHandler(&domain, block) })
        })
        .map_err(|error| explain(&error))?;
        let manager = manager(&domain)?;
        // SAFETY: as above.
        if let Err(error) = done(|block| unsafe { manager.reconnectWithCompletionHandler(block) }) {
            tracing::warn!("Finder does not connect again: {}", error.code);
        }
        resolved(&manager);
        signal(&manager);
        find(&identifier, setup.name, folder.path.clone());
        wait_for_permission(identifier, folder.allowed.clone());
        Ok(Box::new(folder))
    }

    fn only(&self, ids: &[&str]) {
        let wanted: Vec<String> = ids.iter().map(|id| self.identifier(id)).collect();
        for Domain { identifier, name, .. } in domains() {
            if identifier.starts_with(&format!("{}-", self.place)) && !wanted.contains(&identifier) {
                tracing::info!("a folder that is left over in Finder is removed");
                let _ = remove(&identifier, &name);
            }
        }
    }
}

impl Shown for Folder {
    fn folder(&self) -> Option<PathBuf> {
        self.path.get().cloned()
    }

    fn problem(&self) -> Option<String> {
        let wait = "macOS has not switched on this folder yet. Open System Settings, General, Login Items & Extensions, \
                    press the ⓘ next to Mountli, and switch on File Provider.";
        (!self.allowed.load(Ordering::Relaxed)).then(|| wait.to_owned())
    }

    fn end(self: Box<Self>) -> Result<(), String> {
        let manager = manager(&domain(&self.identifier, &self.name))?;
        let reason = ns_string!("Mountli is not running, or this location is paused.");
        let options = NSFileProviderManagerDisconnectionOptions::Temporary;
        // SAFETY: the manager and the text are valid, and the block stays alive until it was called.
        let answer = done(|block| unsafe {
            manager.disconnectWithReason_options_completionHandler(reason, options, block);
        });
        if let Err(error) = answer {
            tracing::warn!("Finder does not disconnect: {}", error.code);
        }
        Ok(())
    }

    fn remove(self: Box<Self>) -> Result<(), String> {
        remove(&self.identifier, &self.name)
    }
}

/// Tells the system that something is new. It then asks what.
async fn watch(identifier: &str, name: &str, files: &Files) {
    let (mut changes, mut told) = (files.changes(), None);
    // Ends together with this.
    let mut fetching = JoinSet::new();
    loop {
        let change = changes.recv().await;
        while fetching.try_join_next().is_some() {}
        match change {
            Ok(Change::Free { id }) => evict(identifier, name, id),
            Ok(Change::Keep { id }) => {
                fetching.spawn(fetch(identifier.to_owned(), name.to_owned(), files.clone(), id));
            }
            Ok(_) | Err(RecvError::Lagged(_)) => {
                let now = files.latest().ok();
                if now == told {
                    continue;
                }
                told = now;
                if let Ok(manager) = manager(&domain(identifier, name)) {
                    signal(&manager);
                }
                tokio::time::sleep(TOGETHER).await;
            }
            Err(RecvError::Closed) => return,
        }
    }
}

#[derive(Debug, PartialEq)]
struct Problem {
    code: isize,
    message: String,
}

impl Problem {
    /// Nobody was there to answer: the connection was interrupted (4097), is not valid (4099), or the answer was cut
    /// off (4101).
    fn nobody_there(&self) -> bool {
        matches!(self.code, 4097 | 4099 | 4101)
    }
}

/// The part of macOS that shows folders can crash, for example right after a folder was removed. macOS starts it again
/// within seconds, and until then every question fails.
fn patiently<T>(pause: Duration, ask: impl Fn() -> Result<T, Problem>) -> Result<T, Problem> {
    for _ in 0..8 {
        match ask() {
            Err(problem) if problem.nobody_there() => {
                tracing::warn!("macOS shows no folders at the moment: {}", problem.code);
                thread::sleep(pause);
            }
            answer => return answer,
        }
    }
    ask()
}

fn explain(error: &Problem) -> String {
    if error.code == NSFileProviderErrorCode::ProviderNotFound.0 || error.code == -2014 {
        return "macOS does not find the part of Mountli that shows folders in Finder. Move Mountli into the folder \
                Applications, and open it from there."
            .to_owned();
    }
    format!("Finder cannot show this folder: {}", error.message)
}

/// Calls something that answers later, and waits for that.
fn wait<T: Send + 'static>(start: impl FnOnce(mpsc::Sender<T>)) -> Option<T> {
    let (tell, told) = mpsc::channel();
    start(tell);
    told.recv_timeout(PATIENCE).ok()
}

fn done(start: impl FnOnce(&DynBlock<dyn Fn(*mut NSError)>)) -> Result<(), Problem> {
    let answer = wait(|tell| {
        start(&RcBlock::new(move |error: *mut NSError| {
            let _ = tell.send(problem(error));
        }));
    });
    match answer {
        Some(None) => Ok(()),
        Some(Some(problem)) => Err(problem),
        None => Err(Problem { code: 0, message: "macOS does not answer".to_owned() }),
    }
}

fn problem(error: *mut NSError) -> Option<Problem> {
    // SAFETY: Apple hands over nothing or an error that is valid as long as the block runs.
    let error = unsafe { error.as_ref() }?;
    Some(Problem { code: error.code(), message: error.localizedDescription().to_string() })
}

fn domain(identifier: &str, name: &str) -> Retained<NSFileProviderDomain> {
    let (identifier, name) = (NSString::from_str(identifier), NSString::from_str(name));
    let new = NSFileProviderDomain::alloc();
    // SAFETY: both texts are valid, and the object is new.
    let domain = unsafe { NSFileProviderDomain::initWithIdentifier_displayName(new, &identifier, &name) };
    // What is deleted goes to the trash of the Mac, and the server hears about a deletion.
    // SAFETY: nobody else has this object yet.
    unsafe { domain.setSupportsSyncingTrash(false) };
    domain
}

fn manager(domain: &NSFileProviderDomain) -> Result<Retained<NSFileProviderManager>, String> {
    // SAFETY: the domain is valid.
    unsafe { NSFileProviderManager::managerForDomain(domain) }.ok_or_else(|| "Finder is not available".to_owned())
}

struct Domain {
    identifier: String,
    name: String,
    allowed: bool,
}

fn domains() -> Vec<Domain> {
    let found = wait(|tell| {
        let block = RcBlock::new(move |domains: *mut NSArray<NSFileProviderDomain>, error: *mut NSError| {
            if let Some(problem) = problem(error) {
                tracing::warn!("macOS does not say which folders are in Finder: {}", problem.code);
            }
            // SAFETY: nothing, or a list that is valid as long as the block runs.
            let all = unsafe { domains.as_ref() }.into_iter().flatten();
            // SAFETY: both only read.
            let describe = |domain: Retained<NSFileProviderDomain>| unsafe {
                Domain {
                    identifier: domain.identifier().to_string(),
                    name: domain.displayName().to_string(),
                    allowed: domain.userEnabled(),
                }
            };
            let _ = tell.send(all.map(describe).collect());
        });
        // SAFETY: this is the function of the class with its two parameters. The one from `objc2` promises a list even
        // after a problem, and that is wrong.
        unsafe {
            let _: () = msg_send![NSFileProviderManager::class(), getDomainsWithCompletionHandler: &*block];
        }
    });
    found.unwrap_or_default()
}

/// What the system did not hand over yet is moved into a folder of its own and stays.
fn remove(identifier: &str, name: &str) -> Result<(), String> {
    let (domain, mode) = (domain(identifier, name), NSFileProviderDomainRemovalMode::PreserveDirtyUserData);
    let ask = || {
        let answer = wait(|tell| {
            let block = RcBlock::new(move |left: *mut NSURL, error: *mut NSError| {
                // SAFETY: nothing, or an address that is valid as long as the block runs.
                let left = unsafe { left.as_ref() }.and_then(NSURL::path).map(|path| path.to_string());
                let _ = tell.send((left.is_some_and(|path| Path::new(&path).exists()), problem(error)));
            });
            // SAFETY: the domain is valid, and the block stays alive until it was called.
            unsafe { NSFileProviderManager::removeDomain_mode_completionHandler(&domain, mode, &block) };
        });
        match answer {
            Some((left, None)) => Ok(left),
            // It was removed before the answer got lost.
            Some((_, Some(error))) if error.code == NSFileProviderErrorCode::ProviderDomainNotFound.0 => Ok(false),
            Some((_, Some(error))) => Err(error),
            None => Err(Problem { code: 0, message: "macOS does not answer".to_owned() }),
        }
    };
    match patiently(AGAIN, ask) {
        Ok(left) => {
            if left {
                tracing::warn!("files that nobody has sent were put aside by macOS, next to the other folders");
            }
            Ok(())
        }
        Err(error) => Err(format!("Finder cannot remove this folder: {}", error.message)),
    }
}

/// What failed because Mountli was not running can be tried again.
fn resolved(manager: &NSFileProviderManager) {
    for code in [NSFileProviderErrorCode::ServerUnreachable, NSFileProviderErrorCode::NotAuthenticated] {
        // SAFETY: the name of the domain is a constant, and no more information is necessary.
        let error = unsafe { NSError::errorWithDomain_code_userInfo(NSFileProviderErrorDomain, code.0, None) };
        // SAFETY: the error is valid, and nobody waits for the block.
        unsafe { manager.signalErrorResolved_completionHandler(&error, &RcBlock::new(|_| {})) };
    }
}

fn signal(manager: &NSFileProviderManager) {
    // SAFETY: the name is a constant, and nobody waits for the block.
    unsafe {
        manager.signalEnumeratorForContainerItemIdentifier_completionHandler(
            NSFileProviderWorkingSetContainerItemIdentifier,
            &RcBlock::new(|_| {}),
        );
    }
}

/// Fetches what somebody wants to keep, and everything in it. macOS knows that from the files themselves, but waits for
/// a quiet moment. Who is about to leave cannot wait for that.
async fn fetch(identifier: String, name: String, files: Files, wanted: u64) {
    let (mut waiting, mut asked) = (vec![wanted], 0);
    while let Some(id) = waiting.pop() {
        if !files.about(wanted).is_ok_and(|item| item.kept) {
            return;
        }
        let Ok(item) = files.about(id) else { continue };
        // macOS hears about a new file a moment after Mountli, and until then it does not know what is meant.
        for _ in 0..40 {
            match download(&identifier, &name, id).await {
                Some(problem) if problem.code == NSFileProviderErrorCode::NoSuchItem.0 => {
                    tokio::time::sleep(Duration::from_millis(250)).await;
                }
                Some(problem) => {
                    tracing::info!("Finder does not fetch a file that is kept: {}", problem.code);
                    break;
                }
                None => {
                    asked += 1;
                    break;
                }
            }
        }
        if item.folder {
            match files.list(id).await {
                Ok(inside) => waiting.extend(inside.into_iter().map(|item| item.id)),
                Err(error) => tracing::info!("a folder that is kept cannot be read: {error}"),
            }
        }
    }
    tracing::debug!("Finder fetches {asked} files and folders that are kept");
}

/// Fetches this now. The call of the File Provider for it, `requestDownloadForItem`, only puts it into the same queue
/// for quiet moments, so this is the one that Finder uses as well. For a folder, it fetches the list.
async fn download(identifier: &str, name: &str, id: u64) -> Option<Problem> {
    let (tell, told) = oneshot::channel();
    {
        let manager = manager(&domain(identifier, name)).ok()?;
        let number = NSString::from_str(&id.to_string());
        // SAFETY: the name is a constant.
        let item = if id == Files::ROOT { unsafe { NSFileProviderRootContainerItemIdentifier } } else { &number };
        let tell = Mutex::new(Some(tell));
        let block = RcBlock::new(move |url: *mut NSURL, error: *mut NSError| {
            // SAFETY: nothing, or an address that is valid as long as the block runs.
            let path = unsafe { url.as_ref() }.and_then(NSURL::path).map(|path| path.to_string());
            if let Some(tell) = tell.lock().unwrap_or_else(PoisonError::into_inner).take() {
                let _ = tell.send(path.ok_or_else(|| problem(error)));
            }
        });
        // SAFETY: the name is valid, and the block belongs to the system until it was called.
        unsafe { manager.getUserVisibleURLForItemIdentifier_completionHandler(item, &block) };
    }
    let path = match tokio::time::timeout(PATIENCE, told).await.ok()?.ok()? {
        Ok(path) => path,
        Err(problem) => return problem,
    };
    let start = move || {
        let url = NSURL::fileURLWithPath(&NSString::from_str(&path));
        let error = NSFileManager::defaultManager().startDownloadingUbiquitousItemAtURL_error(&url).err()?;
        Some(Problem { code: error.code(), message: error.localizedDescription().to_string() })
    };
    tokio::task::spawn_blocking(start).await.ok()?
}

/// Finder keeps the name and removes the content. Files that are open stay.
fn evict(identifier: &str, name: &str, id: u64) {
    let Ok(manager) = manager(&domain(identifier, name)) else { return };
    let number = NSString::from_str(&id.to_string());
    // SAFETY: the name is a constant.
    let item = if id == Files::ROOT { unsafe { NSFileProviderRootContainerItemIdentifier } } else { &number };
    let block = RcBlock::new(|error: *mut NSError| {
        if let Some(problem) = problem(error) {
            tracing::info!("Finder keeps a copy: {}", problem.code);
        }
    });
    // SAFETY: the name is valid, and the block belongs to the system until it was called.
    unsafe { manager.evictItemWithIdentifier_completionHandler(item, &block) };
}

/// Looks again and again until somebody has allowed the folder. Ends together with it.
fn wait_for_permission(identifier: String, allowed: Arc<AtomicBool>) {
    thread::spawn(move || {
        while Arc::strong_count(&allowed) > 1 {
            let found = domains().into_iter().find(|domain| domain.identifier == identifier);
            let now = found.is_none_or(|domain| domain.allowed);
            if allowed.swap(now, Ordering::Relaxed) != now {
                tracing::info!("folders in Finder are allowed: {now}");
            }
            if now {
                return;
            }
            thread::sleep(ASK_AGAIN);
        }
    });
}

/// Where the folder is. The system may need a moment for that.
fn find(identifier: &str, name: &str, path: Arc<OnceLock<PathBuf>>) {
    let (identifier, name) = (identifier.to_owned(), name.to_owned());
    thread::spawn(move || {
        for _ in 0..40 {
            let Ok(manager) = manager(&domain(&identifier, &name)) else { return };
            let found = wait(|tell| {
                let block = RcBlock::new(move |url: *mut NSURL, _: *mut NSError| {
                    // SAFETY: nothing, or an address that is valid as long as the block runs.
                    let _ = tell.send(unsafe { url.as_ref() }.and_then(|url| url.path()).map(|path| path.to_string()));
                });
                // SAFETY: the name is a constant, and the block stays alive until it was called.
                unsafe {
                    manager.getUserVisibleURLForItemIdentifier_completionHandler(
                        NSFileProviderRootContainerItemIdentifier,
                        &block,
                    );
                }
            });
            if let Some(Some(found)) = found {
                let _ = path.set(PathBuf::from(found));
                return;
            }
            thread::sleep(Duration::from_millis(500));
        }
        tracing::warn!("macOS does not say where the folder is");
    });
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    #[test]
    fn macos_gets_a_moment_to_start_again() {
        let (asked, problem) = (Cell::new(0), |code| Problem { code, message: String::new() });
        let ask = |fails: i32, code| {
            asked.set(0);
            patiently(Duration::ZERO, || {
                asked.set(asked.get() + 1);
                if asked.get() > fails { Ok(()) } else { Err(problem(code)) }
            })
        };
        assert_eq!((ask(3, 4097), asked.get()), (Ok(()), 4));
        // Something else does not get better by itself, and neither does this after a while.
        assert_eq!((ask(3, -2014), asked.get()), (Err(problem(-2014)), 1));
        assert_eq!((ask(100, 4099), asked.get()), (Err(problem(4099)), 9));
    }
}
