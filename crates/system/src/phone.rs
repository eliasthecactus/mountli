//! On the iPhone, the Files app shows the folders. The app is often not running, so Apple's extension works with the
//! files itself. Mountli only tells it which locations there are, and asks it how they are.
//!
//! The connection between the two can only be written in Swift. That is the class `MountliPhone` in
//! `apple/App/Phone.swift`, and this is the other half of it.

// Every call into Swift is unsafe by definition.
#![allow(unsafe_code)]

use std::{
    path::PathBuf,
    ptr::NonNull,
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError, TryLockError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use block2::{DynBlock, RcBlock};
use mountli_engine::system::{Desk, HandedOver, Order, Setup, Shown, System};
use mountli_files::{Answer, Look, Wish};
use mountli_storage::{Error, Result};
use objc2::{
    msg_send,
    runtime::{AnyClass, Bool},
};
use objc2_foundation::NSString;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::{
    ENGINE,
    photos::{self, Camera, Copied},
};

/// iOS has to start the extension first, which then may ask the server.
const PATIENCE: Duration = Duration::from_secs(50);
/// A photo may have to come from iCloud first, and a person may think about a question.
const LONG: Duration = Duration::from_secs(15 * 60);
/// Photos that go to the server may take longer, because a video can have any size. In a second, even a slow connection
/// brings this many bytes of it there.
const SLOW: u64 = 64 << 10;
/// How long the interface waits for the first answer about a location.
const FIRST: Duration = Duration::from_millis(1_500);
/// How old an answer may be.
const FRESH: Duration = Duration::from_secs(1);
/// iOS ends the extension when it likes. Only when it fails this often in a row, something is wrong.
const FAILURES: u32 = 3;

pub struct Phone;

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum Reply {
    Ok(String),
    Error(String),
}

/// Asks the part in Swift. Always from a thread that may wait.
fn ask(question: &Value) -> std::result::Result<String, String> {
    ask_for(question, PATIENCE)
}

fn ask_for(question: &Value, patience: Duration) -> std::result::Result<String, String> {
    let class = AnyClass::get(c"MountliPhone").ok_or("this app was built without the part for the Files app")?;
    let question = NSString::from_str(&question.to_string());
    let (tell, told) = mpsc::channel();
    let reply = RcBlock::new(move |answer: NonNull<NSString>| {
        // SAFETY: Swift hands over a text that is valid as long as the block runs.
        let _ = tell.send(unsafe { answer.as_ref() }.to_string());
    });
    let reply: &DynBlock<dyn Fn(NonNull<NSString>)> = &reply;
    // SAFETY: the class has this method, `+ask:reply:`, with these types. Swift copies the block and calls it once.
    let () = unsafe { msg_send![class, ask: &*question, reply: reply] };
    let answer = told.recv_timeout(patience).map_err(|_| "iOS does not answer".to_owned())?;
    match serde_json::from_str(&answer).map_err(|error| error.to_string())? {
        Reply::Ok(answer) => Ok(answer),
        Reply::Error(why) => Err(why),
    }
}

/// Before the app starts. Only then, iOS takes work for the time when nobody has the app open.
pub fn begin() {
    if let Some(class) = AnyClass::get(c"MountliPhone") {
        let photos = RcBlock::new(|| Bool::new(bring_photos()));
        let photos: &DynBlock<dyn Fn() -> Bool> = &photos;
        // SAFETY: the class has this method, `+begin:`, with this type. Swift copies the block. It holds on to nothing,
        // so any thread may call it.
        let () = unsafe { msg_send![class, begin: photos] };
    }
}

struct Swift;

/// A short answer in the form that Swift and this file have agreed on.
fn read<T: serde::de::DeserializeOwned>(question: &Value) -> Result<T> {
    let answer = ask_for(question, LONG).map_err(Error::Here)?;
    serde_json::from_str(&answer).map_err(|error| Error::Here(error.to_string()))
}

impl Camera for Swift {
    fn all(&self) -> Result<Vec<String>> {
        read(&json!({ "what": "photos" }))
    }

    fn copy(&self, photos: &[String]) -> Result<Vec<Copied>> {
        read(&json!({ "what": "copy", "ids": photos }))
    }
}

/// Brings new photos into all locations that want them. Says whether everything has arrived.
fn bring_photos() -> bool {
    static WORK: Mutex<()> = Mutex::new(());
    static AGAIN: AtomicBool = AtomicBool::new(false);
    AGAIN.store(true, Ordering::SeqCst);
    // Only one at a time, because all of them want the same photos. Whoever is at work begins again after that.
    let _work = match WORK.try_lock() {
        Ok(work) => work,
        Err(TryLockError::Poisoned(work)) => work.into_inner(),
        Err(TryLockError::WouldBlock) => return false,
    };
    let mut all = false;
    while AGAIN.swap(false, Ordering::SeqCst) {
        all = bring_all();
        // If iOS has ended the app in the middle, copies are left over. They would need their space for ever.
        let _ = Swift.copy(&[]);
    }
    all
}

fn bring_all() -> bool {
    let engine = ENGINE.lock().unwrap_or_else(PoisonError::into_inner).as_ref().map(|(_, engine)| engine.clone());
    let Some(engine) = engine else { return false };
    let Ok(overview) = engine.overview() else { return false };
    let mut wanted = overview.locations.into_iter().filter(|location| !location.photos.is_empty()).peekable();
    if wanted.peek().is_none() {
        return true;
    }
    if !Phone.sees_photos(false) {
        return false;
    }
    wanted.fold(true, |all, location| {
        let ask = |asked: &Wish| {
            let size = match asked {
                Wish::Photos { photos, .. } => photos.iter().map(|photo| photo.size).sum(),
                _ => 0,
            };
            wish_for(&location.id, asked, LONG + Duration::from_secs(size / SLOW))
        };
        let answer = photos::bring(&engine, &location.id, &Swift, &ask);
        if let Err(error) = &answer {
            tracing::warn!("photos: {}", error.code());
        }
        all && answer.is_ok()
    })
}

struct Folder {
    id: String,
    path: Arc<OnceLock<PathBuf>>,
    problem: Arc<OnceLock<String>>,
    state: State,
}

impl System for Phone {
    fn keeps_files(&self) -> bool {
        true
    }

    /// Only the Mac lets an app decide this.
    fn can_keep(&self) -> bool {
        false
    }

    /// The extension listens itself.
    fn knows_costs(&self) -> bool {
        true
    }

    fn has_photos(&self) -> bool {
        true
    }

    fn sees_photos(&self, asks: bool) -> bool {
        ask_for(&json!({ "what": "see photos", "ask": asks }), LONG).is_ok_and(|answer| answer == "true")
    }

    fn has_little_memory(&self) -> bool {
        true
    }

    /// iOS cannot disconnect a folder, only remove it.
    fn can_pause(&self) -> bool {
        false
    }

    fn hand_over(&self, order: Order<'_>) -> Option<std::result::Result<HandedOver, String>> {
        let (path, problem) = (Arc::new(OnceLock::new()), Arc::new(OnceLock::new()));
        let secrets = json!(order.secrets).to_string();
        let place = json!({
            "target": json!(order.target).to_string(), "secrets": secrets, "readOnly": order.read_only,
            "never": order.never, "saveMoney": order.save_money,
        });
        let question = json!({ "what": "show", "id": order.id, "name": order.name, "place": place });
        let desk = Arc::new(Remote { id: order.id.to_owned(), state: Arc::default() });
        let (found, wrong, first) = (path.clone(), problem.clone(), desk.clone());
        // The window does not wait for the Files app.
        thread::spawn(move || match ask(&question) {
            Ok(answer) => {
                let _ = found.set(PathBuf::from(answer));
                let _ = first.refresh();
                // Somebody may have just said that this location gets photos.
                let _ = ask(&json!({ "what": "bring photos" }));
            }
            Err(why) => {
                tracing::error!("the Files app does not take a location");
                let _ = wrong.set(why);
            }
        });
        let shown = Box::new(Folder { id: order.id.to_owned(), path, problem, state: desk.state.clone() });
        Some(Ok(HandedOver { shown, desk }))
    }

    fn show(&self, _: Setup<'_>, _: &Handle) -> std::result::Result<Box<dyn Shown>, String> {
        Err("the files belong to the Files app".to_owned())
    }

    fn only(&self, ids: &[&str]) {
        let question = json!({ "what": "only", "ids": ids });
        if ask(&question).is_err() {
            tracing::warn!("a folder that is left over in the Files app stays there");
        }
    }
}

impl Shown for Folder {
    fn folder(&self) -> Option<PathBuf> {
        self.path.get().filter(|path| !path.as_os_str().is_empty()).cloned()
    }

    fn problem(&self) -> Option<String> {
        let wait =
            "iOS has not switched it on yet. Open the Files app, tap Browse and then Mountli, and choose Turn On.";
        self.problem.get().cloned().or_else(|| lock(&self.state.0).switched_off.then(|| wait.to_owned()))
    }

    /// The folder stays in the Files app, also when nobody has Mountli open.
    fn end(self: Box<Self>) -> std::result::Result<(), String> {
        Ok(())
    }

    fn remove(self: Box<Self>) -> std::result::Result<(), String> {
        ask(&json!({ "what": "remove", "id": self.id })).map(drop)
    }
}

/// The files of a location in the extension.
struct Remote {
    id: String,
    state: State,
}

type State = Arc<(Mutex<Known>, Condvar)>;

#[derive(Default)]
struct Known {
    switched_off: bool,
    look: Option<Look>,
    at: Option<Instant>,
    asking: bool,
    failures: u32,
    error: Option<Error>,
}

fn lock(state: &Mutex<Known>) -> MutexGuard<'_, Known> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

fn wish(id: &str, asked: &Wish) -> Result<Answer> {
    wish_for(id, asked, PATIENCE)
}

fn wish_for(id: &str, wish: &Wish, patience: Duration) -> Result<Answer> {
    let here = |why: String| Error::Here(why);
    let wish = serde_json::to_string(wish).map_err(|error| here(error.to_string()))?;
    let answer = ask_for(&json!({ "what": "wish", "id": id, "wish": wish }), patience).map_err(here)?;
    serde_json::from_str::<Result<Answer>>(&answer).map_err(|error| here(error.to_string()))?
}

fn refresh(id: &str, state: &(Mutex<Known>, Condvar)) -> Result<Look> {
    let answer = wish(id, &Wish::Look).and_then(|answer| match answer {
        Answer::Look(look) => Ok(*look),
        _ => Err(Error::Here("the parts of Mountli have different versions".to_owned())),
    });
    let allowed = ask(&json!({ "what": "allowed", "id": id }));
    let mut known = lock(&state.0);
    (known.asking, known.at) = (false, Some(Instant::now()));
    if let Ok(allowed) = allowed {
        known.switched_off = allowed == "false";
    }
    match &answer {
        Ok(look) => (known.look, known.error, known.failures) = (Some(look.clone()), None, 0),
        Err(error) => {
            known.failures += 1;
            if known.failures >= FAILURES {
                (known.look, known.error) = (None, Some(error.clone()));
            }
        }
    }
    state.1.notify_all();
    answer
}

impl Remote {
    fn refresh(&self) -> Result<Look> {
        refresh(&self.id, &self.state)
    }
}

impl Desk for Remote {
    /// The interface asks every second, and never waits for more than the first answer.
    fn look(&self, now: bool) -> Result<Look> {
        if now {
            return self.refresh();
        }
        let mut known = lock(&self.state.0);
        if !known.asking && known.at.is_none_or(|at| at.elapsed() > FRESH) {
            known.asking = true;
            let (id, state) = (self.id.clone(), self.state.clone());
            thread::spawn(move || refresh(&id, &state));
        }
        if known.look.is_none() && known.error.is_none() {
            let waiting = self.state.1.wait_timeout_while(known, FIRST, |known| known.look.is_none());
            known = waiting.unwrap_or_else(PoisonError::into_inner).0;
        }
        let late = || Error::Here("the Files app has not answered yet".to_owned());
        known.look.clone().ok_or_else(|| known.error.clone().unwrap_or_else(late))
    }

    fn ask(&self, asked: Wish) -> Result<Answer> {
        let answer = wish(&self.id, &asked)?;
        if matches!(answer, Answer::Done) {
            // Whoever has changed something wants to see it.
            let _ = self.refresh();
        }
        Ok(answer)
    }
}
