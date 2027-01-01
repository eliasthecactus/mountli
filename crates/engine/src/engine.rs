use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use mountli_files::{Answer, Choice, Files, Wish};
use mountli_storage::{Secrets, Storage, Target};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::{
    Abilities, Error, Form, Listing, Location, Overview, Result, Settings, Step, VERSION, examples,
    locations::{self, Running, Source},
    store::{Saved, Store},
    system::{Nothing, System},
    vault::{Safe, Vault},
};

/// How long a person waits for the answer whether a location works.
const PATIENCE: Duration = Duration::from_secs(25);

pub struct Engine {
    data: PathBuf,
    system: Box<dyn System>,
    vault: Mutex<Vault>,
    state: Mutex<State>,
    /// Does everything that waits for a server. Taken out at the end.
    runtime: Option<Runtime>,
}

struct State {
    store: Store,
    examples: bool,
    running: BTreeMap<String, Running>,
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    // A panic elsewhere cannot leave half a change behind, SQLite takes care of that.
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Engine {
    /// Opens the data in this folder and keeps everybody else out until the engine is dropped. Nothing is shown before
    /// [`Engine::start`].
    pub fn open(dir: &Path, system: Box<dyn System>, safe: Box<dyn Safe>) -> Result<Self> {
        Self::new(dir, Store::open(dir)?, false, system, Vault::new(dir, safe))
    }

    /// An engine with made-up locations that writes nothing to the disk.
    pub fn with_examples() -> Result<Self> {
        Self::new(Path::new(""), Store::in_memory()?, true, Box::new(Nothing), Vault::in_memory())
    }

    fn new(data: &Path, store: Store, examples: bool, system: Box<dyn System>, vault: Vault) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .map_err(|error| Error::System(error.to_string()))?;
        Ok(Self {
            data: data.to_owned(),
            system,
            vault: Mutex::new(vault),
            state: Mutex::new(State { store, examples, running: BTreeMap::new() }),
            runtime: Some(runtime),
        })
    }

    fn runtime(&self) -> Result<&Runtime> {
        self.runtime.as_ref().ok_or_else(|| Error::System("Mountli is ending".to_owned()))
    }

    /// Shows all locations. Opening the vault can show a question of the system, so this may take a while.
    pub fn start(&self) -> Result<()> {
        let all = lock(&self.state).store.locations()?;
        let known: Vec<&str> = all.iter().map(|saved| saved.id.as_str()).collect();
        if !self.data.as_os_str().is_empty() {
            locations::sweep(&self.data, &known);
        }
        self.system.only(&known);
        all.iter().filter(|saved| !saved.paused).try_for_each(|saved| self.run(saved))
    }

    /// Starts a location, or starts it again with what is new about it.
    fn run(&self, saved: &Saved) -> Result<()> {
        let secrets = lock(&self.vault).get(&saved.id);
        let mut state = lock(&self.state);
        if let Some(old) = state.running.remove(&saved.id) {
            old.end()?;
        }
        let running = Running::start(&self.data, saved, secrets, &*self.system, self.runtime()?.handle());
        state.running.insert(saved.id.clone(), running);
        Ok(())
    }

    /// Takes all folders away. What is not on the server yet stays on this device and is sent after the next start.
    pub fn end(&self) {
        let running = std::mem::take(&mut lock(&self.state).running);
        for location in running.into_values() {
            if let Err(error) = location.end() {
                tracing::warn!("a location did not end well: {}", error.code());
            }
        }
    }

    pub fn overview(&self) -> Result<Overview> {
        let state = lock(&self.state);
        let describe = |saved: Saved| locations::describe(&saved, state.running.get(&saved.id));
        Ok(Overview {
            version: VERSION.to_owned(),
            examples: state.examples,
            can: Abilities {
                keep: self.system.can_keep(),
                pause: self.system.can_pause(),
                limit: !self.system.keeps_files(),
            },
            settings: state.store.settings()?,
            locations: match state.examples {
                true => examples::locations(),
                false => state.store.locations()?.into_iter().map(describe).collect::<Result<Vec<Location>>>()?,
            },
        })
    }

    /// The one way in for every interface: the name of a call and its parameters as JSON.
    ///
    /// It may wait for the disk or for a server, so an asynchronous caller moves it to a thread of its own.
    pub fn call(&self, call: &str, params: Value) -> Result<Value> {
        let examples = lock(&self.state).examples;
        match call {
            "overview" => {}
            "settings.set" => {
                let settings: Settings = read(call, "settings", params)?;
                lock(&self.state).store.set_settings(&settings)?;
            }
            "examples.show" => {
                let on: bool = read(call, "on", params)?;
                lock(&self.state).examples = on;
            }
            // The interface says that it is on the screen. The smoke test waits for this line.
            "ready" => {
                tracing::info!("interface ready");
                return Ok(Value::Null);
            }
            "files.list" if examples => return Ok(json!(examples::listing())),
            // Made-up locations can be looked at, and every button does nothing.
            name if examples && KNOWN.contains(&name) => {}
            "location.test" => {
                let form: Form = read(call, "form", params.clone())?;
                let id: Option<String> = read(call, "id", params)?;
                self.test(&form, id.as_deref())?;
                return Ok(Value::Null);
            }
            "location.add" => self.add(&read(call, "form", params)?)?,
            "location.change" => {
                let form: Form = read(call, "form", params.clone())?;
                self.change(&read::<String>(call, "id", params)?, &form)?;
            }
            "location.remove" => {
                let force: Option<bool> = read(call, "force", params.clone())?;
                self.remove(&read::<String>(call, "id", params)?, force.unwrap_or(false))?;
            }
            "location.pause" => {
                let paused: bool = read(call, "paused", params.clone())?;
                self.pause(&read::<String>(call, "id", params)?, paused)?;
            }
            "location.retry" => self.retry(&read::<String>(call, "id", params)?)?,
            "location.deletions" => {
                let agree: bool = read(call, "agree", params.clone())?;
                self.ask(&read::<String>(call, "id", params)?, Wish::Delete { agree })?;
            }
            "conflict.decide" => {
                let choice: Decision = read(call, "choice", params.clone())?;
                let id: u64 = read(call, "file", params.clone())?;
                let wish = Wish::Decide { id, choice: choice.into() };
                self.ask(&read::<String>(call, "id", params)?, wish)?;
            }
            "files.list" => {
                let folder: Option<u64> = read(call, "folder", params.clone())?;
                let id: String = read(call, "id", params)?;
                return Ok(json!(self.list(&id, folder.unwrap_or(Files::ROOT))?));
            }
            "files.keep" => {
                let keep: bool = read(call, "keep", params.clone())?;
                let id: u64 = read(call, "file", params.clone())?;
                self.ask(&read::<String>(call, "id", params)?, Wish::Keep { id, keep })?;
            }
            "files.free" => {
                let id: u64 = read(call, "file", params.clone())?;
                self.ask(&read::<String>(call, "id", params)?, Wish::Free { id })?;
            }
            _ => return Err(Error::UnknownCall(call.to_owned())),
        }
        Ok(json!(self.overview()?))
    }

    fn source(&self, id: &str) -> Result<Source> {
        lock(&self.state).running.get(id).and_then(|running| running.files.clone()).ok_or(Error::Unknown)
    }

    /// The files of a location that is running in this process.
    pub fn files(&self, id: &str) -> Result<Files> {
        match self.source(id)? {
            Source::Here(files) => Ok(files),
            Source::There(_) => Err(Error::Unknown),
        }
    }

    fn ask(&self, id: &str, wish: Wish) -> Result<Answer> {
        self.source(id)?.ask(wish, self.runtime()?.handle())
    }

    fn list(&self, id: &str, folder: u64) -> Result<Listing> {
        let Answer::List { way, items } = self.ask(id, Wish::List { folder })? else {
            return Err(locations::unexpected());
        };
        let way = way.into_iter().map(|item| Step { id: item.id, name: item.name }).collect();
        let mut entries: Vec<_> = items.into_iter().map(locations::entry).collect();
        entries.sort_by_cached_key(|entry| (entry.kind != crate::Kind::Folder, entry.name.to_lowercase()));
        Ok(Listing { folder, way, entries })
    }

    /// What is in the form, together with the secrets that are known already and were not filled in again.
    fn complete(&self, form: &Form, id: Option<&str>) -> Result<(Target, Secrets)> {
        let mut secrets = match id {
            Some(id) => lock(&self.vault).get(id)?,
            None => Secrets::default(),
        };
        let given = form.secrets.iter().filter(|(_, value)| !value.is_empty());
        secrets.0.extend(given.map(|(name, value)| (name.clone(), value.clone())));
        let options = form.options.iter().map(|(name, value)| (name.clone(), value.trim().to_owned()));
        let options = options.filter(|(_, value)| !value.is_empty()).collect();
        Ok((Target { provider: form.provider, options }, secrets))
    }

    /// Asks the server whether this location works. Changes nothing.
    fn test(&self, form: &Form, id: Option<&str>) -> Result<()> {
        let (target, secrets) = self.complete(form, id)?;
        let answer = self.runtime()?.block_on(async {
            let storage = Storage::new(&target, &secrets)?;
            let late = || mountli_storage::Error::Unreachable("it does not answer".to_owned());
            tokio::time::timeout(PATIENCE, storage.list("/")).await.unwrap_or_else(|_| Err(late()))
        });
        Ok(answer.map(drop)?)
    }

    fn add(&self, form: &Form) -> Result<()> {
        let mut number = [0_u8; 8];
        getrandom::fill(&mut number).map_err(|error| Error::System(error.to_string()))?;
        let id: String = number.iter().map(|byte| format!("{byte:02x}")).collect();
        self.save(id, form, false)
    }

    fn change(&self, id: &str, form: &Form) -> Result<()> {
        let old = lock(&self.state).store.location(id)?;
        self.save(id.to_owned(), form, old.paused)
    }

    fn save(&self, id: String, form: &Form, paused: bool) -> Result<()> {
        let (target, secrets) = self.complete(form, Some(&id))?;
        // Says at once what is missing.
        {
            let _inside = self.runtime()?.enter();
            Storage::new(&target, &secrets)?;
        }
        let name = self.free_name(&id, &form.name, &target)?;
        let saved = Saved { id, name, target, read_only: form.read_only, paused, limit: form.limit };
        lock(&self.vault).set(&saved.id, Some(secrets))?;
        lock(&self.state).store.set_location(&saved)?;
        if paused { Ok(()) } else { self.run(&saved) }
    }

    /// The name is also the name of a folder, so it has to work as one, and only once.
    fn free_name(&self, id: &str, wanted: &str, target: &Target) -> Result<String> {
        let clean = |name: &str| {
            let name: String =
                name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { ' ' } else { c }).collect();
            name.trim().trim_matches('.').trim().chars().take(60).collect::<String>()
        };
        let mut wanted = clean(wanted);
        if wanted.is_empty() {
            wanted = clean(&target.address());
        }
        if wanted.is_empty() {
            "Location".clone_into(&mut wanted);
        }
        let others: Vec<String> = lock(&self.state)
            .store
            .locations()?
            .into_iter()
            .filter(|saved| saved.id != id)
            .map(|saved| saved.name.to_lowercase())
            .collect();
        let taken = |name: &String| others.contains(&name.to_lowercase());
        let numbered = (2..).map(|number| format!("{wanted} {number}"));
        Ok(std::iter::once(wanted.clone()).chain(numbered).find(|name| !taken(name)).unwrap_or(wanted))
    }

    fn remove(&self, id: &str, force: bool) -> Result<()> {
        let mut state = lock(&self.state);
        let saved = state.store.location(id)?;
        if !force {
            // A location that is paused has to start once more, so that it can say what it has.
            let waiting = match state.running.get(id) {
                Some(running) => running.waiting()?,
                None => self.look_at(&saved)?,
            };
            if waiting > 0 {
                return Err(Error::Waiting(waiting));
            }
        }
        match state.running.remove(id) {
            Some(running) => {
                running.remove(&self.data, id)?;
                state.store.remove_location(id)?;
            }
            None => {
                locations::clean(&locations::dir(&self.data, id));
                state.store.remove_location(id)?;
                // While it is paused, a system may still show its folder.
                let all = state.store.locations()?;
                self.system.only(&all.iter().map(|saved| saved.id.as_str()).collect::<Vec<_>>());
            }
        }
        drop(state);
        lock(&self.vault).set(id, None)
    }

    /// How many changes a location has that is not running.
    fn look_at(&self, saved: &Saved) -> Result<usize> {
        let secrets = lock(&self.vault).get(&saved.id);
        Running::start(&self.data, saved, secrets, &Nothing, self.runtime()?.handle()).waiting()
    }

    fn pause(&self, id: &str, paused: bool) -> Result<()> {
        let saved = {
            let mut state = lock(&self.state);
            let saved = Saved { paused, ..state.store.location(id)? };
            state.store.set_location(&saved)?;
            if paused && let Some(running) = state.running.remove(id) {
                running.end()?;
            }
            saved
        };
        if paused { Ok(()) } else { self.run(&saved) }
    }

    fn retry(&self, id: &str) -> Result<()> {
        let saved = lock(&self.state).store.location(id)?;
        let secrets = lock(&self.vault).get(id)?;
        match self.files(id) {
            Ok(files) => {
                let storage = {
                    let _inside = self.runtime()?.enter();
                    Storage::new(&saved.target, &secrets)?
                };
                files.set_storage(storage);
                Ok(())
            }
            Err(_) => self.run(&saved),
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        self.end();
        if let Some(runtime) = self.runtime.take() {
            // Also possible inside another runtime, which a normal end is not.
            runtime.shutdown_background();
        }
    }
}

/// The calls that change a location.
const KNOWN: [&str; 10] = [
    "conflict.decide",
    "files.free",
    "files.keep",
    "location.add",
    "location.change",
    "location.deletions",
    "location.pause",
    "location.remove",
    "location.retry",
    "location.test",
];

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Decision {
    Both,
    Mine,
    Other,
}

impl From<Decision> for Choice {
    fn from(decision: Decision) -> Self {
        match decision {
            Decision::Both => Self::Both,
            Decision::Mine => Self::Mine,
            Decision::Other => Self::Other,
        }
    }
}

fn read<T: DeserializeOwned>(call: &str, name: &str, mut params: Value) -> Result<T> {
    let value = params.get_mut(name).map(Value::take).unwrap_or_default();
    serde_json::from_value(value)
        .map_err(|e| Error::Invalid { call: call.to_owned(), reason: format!("{name:?}: {e}") })
}

#[cfg(test)]
mod tests {
    use mountli_testserver::TestServer;

    use super::*;
    use crate::vault::KeyFile;

    fn open(dir: &Path) -> Engine {
        let engine = Engine::open(dir, Box::new(Nothing), Box::new(KeyFile(dir.join("vault.key")))).unwrap();
        engine.start().unwrap();
        engine
    }

    fn form(server: &TestServer) -> Value {
        json!({ "name": "Cloud", "provider": "webdav", "options": { "address": server.address() }, "secrets": { "password": "secret" } })
    }

    /// Asks again until the answer fits.
    fn until(engine: &Engine, fits: impl Fn(&Location) -> bool) -> Location {
        for _ in 0..200 {
            let location = engine.overview().unwrap().locations.remove(0);
            if fits(&location) {
                return location;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        panic!("{:#?}", engine.overview().unwrap().locations);
    }

    #[test]
    fn a_new_device_has_no_locations() {
        let dir = tempfile::tempdir().unwrap();
        let overview = open(dir.path()).overview().unwrap();
        assert!(overview.locations.is_empty() && !overview.examples);
    }

    #[test]
    fn examples_are_never_stored() {
        let dir = tempfile::tempdir().unwrap();
        let engine = open(dir.path());
        let shown = engine.call("examples.show", json!({ "on": true })).unwrap();
        assert_eq!(shown["locations"].as_array().unwrap().len(), 4);
        drop(engine);
        assert!(open(dir.path()).overview().unwrap().locations.is_empty());
    }

    #[test]
    fn each_change_returns_the_new_overview() {
        let engine = Engine::with_examples().unwrap();
        let after = engine.call("settings.set", json!({ "settings": { "theme": "dark" } })).unwrap();
        assert_eq!(after["settings"]["theme"], "dark");
    }

    /// `src/lib/types.ts` counts on these names.
    #[test]
    fn the_interface_gets_the_shape_it_knows() {
        let overview = Engine::with_examples().unwrap().call("overview", Value::Null).unwrap();
        let cloud = &overview["locations"][0];
        assert_eq!(cloud["provider"], "webdav");
        assert_eq!(cloud["readOnly"], false);
        assert_eq!(cloud["waiting"]["files"], 2);
        let first = json!({ "name": "Offer Meiringen.docx", "kind": "file", "place": "sending", "event": "sending", "percent": 64 });
        assert_eq!(cloud["activity"][0], first);
        assert!(overview["locations"][3]["unreachableSince"].is_u64());
    }

    #[test]
    fn nonsense_is_refused_with_a_stable_code() {
        let engine = Engine::with_examples().unwrap();
        let code = |call, params| json!(engine.call(call, params).unwrap_err())["code"].clone();
        assert_eq!(code("locations.explode", json!({})), "unknown-call");
        assert_eq!(code("settings.set", json!({})), "invalid");
        assert_eq!(code("settings.set", json!({ "settings": { "theme": "pink" } })), "invalid");
        assert_eq!(code("settings.set", json!({ "settings": { "colour": 1 } })), "invalid");
        assert_eq!(code("examples.show", json!("on")), "invalid");
    }

    #[test]
    fn a_location_works_from_the_form_to_the_last_restart() {
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        server.control.write("/Letter.txt", "hello");
        let engine = open(dir.path());
        assert_eq!(engine.call("location.test", json!({ "form": form(&server) })).unwrap(), Value::Null);
        let added = engine.call("location.add", json!({ "form": form(&server) })).unwrap();
        assert!(!added.to_string().contains("secret"), "{added}");
        let id = added["locations"][0]["id"].as_str().unwrap().to_owned();
        let listing = engine.call("files.list", json!({ "id": id })).unwrap();
        assert_eq!(listing["entries"][0]["name"], "Letter.txt");

        let letter = listing["entries"][0]["id"].clone();
        engine.call("files.keep", json!({ "id": id, "file": letter, "keep": true })).unwrap();
        let location = until(&engine, |location| location.space.used == 5);
        assert_eq!((location.kept[0].name.as_str(), location.place), ("Letter.txt", crate::Place::Both));

        let files = engine.files(&id).unwrap();
        files.create_folder(Files::ROOT, "New").unwrap();
        drop(files);
        drop(engine);
        let engine = open(dir.path());
        assert_eq!(engine.overview().unwrap().locations[0].name, "Cloud");
        for _ in 0..100 {
            if server.control.all().contains_key("/New") {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(server.control.all().contains_key("/New"));
        let after = engine.call("location.remove", json!({ "id": id })).unwrap();
        assert!(after["locations"].as_array().unwrap().is_empty());
        assert!(!locations::dir(dir.path(), &id).exists());
        assert!(server.control.all().contains_key("/Letter.txt"));
    }

    #[test]
    fn a_location_with_changes_is_not_removed_by_accident() {
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let engine = open(dir.path());
        let added = engine.call("location.add", json!({ "form": form(&server) })).unwrap();
        let id = added["locations"][0]["id"].as_str().unwrap().to_owned();
        server.control.fall_silent();
        drop(engine.files(&id).unwrap().create_file(Files::ROOT, "New.txt").unwrap());
        let refused = json!(engine.call("location.remove", json!({ "id": id })).unwrap_err());
        assert_eq!(refused["code"], "waiting");
        engine.call("location.pause", json!({ "id": id, "paused": true })).unwrap();
        assert_eq!(json!(engine.call("location.remove", json!({ "id": id })).unwrap_err())["code"], "waiting");
        engine.call("location.remove", json!({ "id": id, "force": true })).unwrap();
        assert!(engine.overview().unwrap().locations.is_empty());
    }

    #[test]
    fn a_form_says_what_is_wrong_with_it() {
        let dir = tempfile::tempdir().unwrap();
        let engine = open(dir.path());
        let code =
            |form: Value| json!(engine.call("location.test", json!({ "form": form })).unwrap_err())["code"].clone();
        assert_eq!(code(json!({ "name": "", "provider": "sftp" })), "address");
        assert_eq!(code(json!({ "name": "", "provider": "floppy" })), "invalid");
        let nobody = json!({ "name": "", "provider": "webdav", "options": { "address": "http://127.0.0.1:9" } });
        assert_eq!(code(nobody), "unreachable");
        assert!(engine.overview().unwrap().locations.is_empty());
    }

    #[test]
    fn two_locations_never_share_a_folder() {
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let engine = open(dir.path());
        for name in ["Cloud", "cloud", "../up:here", ""] {
            let mut form = form(&server);
            form["name"] = json!(name);
            engine.call("location.add", json!({ "form": form })).unwrap();
        }
        let names: Vec<_> = engine.overview().unwrap().locations.into_iter().map(|location| location.name).collect();
        assert_eq!(names[..3], ["Cloud", "cloud 2", "up here"]);
        assert!(names[3].starts_with("127.0.0.1"), "{names:?}");
    }
}
