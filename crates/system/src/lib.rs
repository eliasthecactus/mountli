//! What the engine needs from each system: a way to show folders, and a safe for the key of the vault.

pub mod documents;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod mac;
#[cfg(any(target_os = "linux", windows))]
mod network;
#[cfg(target_os = "ios")]
mod phone;
#[cfg(any(test, target_os = "ios"))]
mod photos;
#[cfg(windows)]
mod windows;

use std::{
    path::{Path, PathBuf},
    sync::{Arc, Mutex, Once, PoisonError},
};

#[cfg(not(any(target_os = "android", target_os = "ios")))]
use keyring::{Entry, Error};
#[cfg(target_os = "ios")]
use keyring_core::{Entry, Error, api::CredentialStoreApi};
use mountli_engine::{
    Engine, Result,
    system::{Nothing, System},
    vault::{Key, KeyFile, Safe},
};

/// Names a file for the key, for computers without a safe, such as a server.
const KEY_FILE: &str = "MOUNTLI_KEY_FILE";

/// What a system wants to hear before the app starts.
pub fn before_the_start() {
    #[cfg(target_os = "ios")]
    phone::begin();
}

/// The engine with everything that this system offers.
pub fn open(data: &Path) -> Result<Engine> {
    Engine::open(data, system(data), safe(data))
}

static ENGINE: Mutex<Option<(PathBuf, Arc<Engine>)>> = Mutex::new(None);

/// The one engine of this process, for a window and a system that do not know which of them comes first. Everybody names
/// the same folder. Nothing is shown before [`started`].
pub fn shared(data: &Path) -> Result<Arc<Engine>> {
    let mut shared = ENGINE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((folder, engine)) = &*shared {
        return if folder == data { Ok(engine.clone()) } else { Err(mountli_engine::Error::InUse) };
    }
    let engine = open(data)?;
    // On a phone, an app that is not in front sleeps and hears no browser.
    let phone = cfg!(any(target_os = "ios", target_os = "android"));
    let engine = Arc::new(if phone { engine } else { engine.with_browser() });
    *shared = Some((data.to_owned(), engine.clone()));
    Ok(engine)
}

/// The same, with all its locations. The system may ask for a password first, so this can take a while.
pub fn started(data: &Path) -> Result<Arc<Engine>> {
    static START: Once = Once::new();
    let engine = shared(data)?;
    START.call_once(|| {
        if let Err(error) = engine.start() {
            tracing::error!("the locations cannot start: {}", error.code());
        }
    });
    Ok(engine)
}

/// The same as [`open`] without folders, to look at what is there.
pub fn look(data: &Path) -> Result<Engine> {
    Engine::open(data, Box::new(Nothing), safe(data))
}

#[cfg_attr(
    not(any(target_os = "macos", windows)),
    expect(unused_variables, reason = "only some systems have to tell two copies apart")
)]
fn system(data: &Path) -> Box<dyn System> {
    #[cfg(target_os = "linux")]
    return Box::new(linux::Folders::new());
    #[cfg(windows)]
    return Box::new(windows::Folders::new(data));
    #[cfg(target_os = "macos")]
    if let Some(finder) = mac::Finder::new(data) {
        return Box::new(finder);
    }
    #[cfg(target_os = "ios")]
    return Box::new(phone::Phone);
    #[cfg(target_os = "android")]
    return Box::new(documents::DOCUMENTS.clone());
    #[cfg(not(any(target_os = "linux", windows, target_os = "ios", target_os = "android")))]
    Box::new(Nothing)
}

#[cfg_attr(not(target_os = "android"), expect(unused_variables, reason = "only Android needs a file next to the data"))]
fn safe(data: &Path) -> Box<dyn Safe> {
    if let Some(path) = std::env::var_os(KEY_FILE) {
        return Box::new(KeyFile(PathBuf::from(path)));
    }
    // No other app can read this folder, and the system encrypts it.
    #[cfg(target_os = "android")]
    return Box::new(KeyFile(data.join("vault.key")));
    #[cfg(not(target_os = "android"))]
    Box::new(SystemSafe)
}

/// Keychain, Windows Credential Manager or the Secret Service.
#[cfg(not(target_os = "android"))]
struct SystemSafe;

#[cfg(not(target_os = "android"))]
impl SystemSafe {
    #[cfg(not(target_os = "ios"))]
    fn entry() -> std::result::Result<Entry, String> {
        Entry::new("Mountli", "logins").map_err(explain)
    }

    #[cfg(target_os = "ios")]
    fn entry() -> std::result::Result<Entry, String> {
        let keychain = apple_native_keyring_store::protected::Store::new().map_err(explain)?;
        keychain.build("Mountli", "logins", None).map_err(explain)
    }
}

#[cfg(not(target_os = "android"))]
fn explain(error: Error) -> String {
    match error {
        Error::NoStorageAccess(_) | Error::PlatformFailure(_) => format!(
            "this system has no safe for keys, or it is closed ({error}). On a server, name a file for the key with \
             {KEY_FILE}."
        ),
        error => error.to_string(),
    }
}

#[cfg(not(target_os = "android"))]
impl Safe for SystemSafe {
    fn get(&self) -> std::result::Result<Option<Key>, String> {
        match Self::entry()?.get_secret() {
            Ok(key) => key.try_into().map(Some).map_err(|_| "the key in the safe is damaged".to_owned()),
            Err(Error::NoEntry) => Ok(None),
            Err(error) => Err(explain(error)),
        }
    }

    fn set(&self, key: &Key) -> std::result::Result<(), String> {
        Self::entry()?.set_secret(key).map_err(explain)
    }
}
