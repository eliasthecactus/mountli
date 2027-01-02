use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::Duration,
};

use mountli_files::{Answer, Choice, Files, Never, Wish};
use mountli_storage::{
    Access, CRYPTOMATOR, Provider, RCLONE, Secrets, Speed, Storage, Target, VAULT, VAULT_KEY, VAULT_OPTIONS,
    VAULT_SALT, oauth::Keeper,
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use crate::{
    Abilities, Error, Form, Found, Listing, Location, Overview, Result, Settings, SignIn, Step, Trashed, VERSION,
    examples,
    locations::{self, Running, Source},
    login::{self, Logins},
    moving::{self, Place},
    pace::Pace,
    store::{Saved, Store},
    system::{Nothing, System},
    vault::{Safe, Vault},
};

/// How long a person waits for the answer whether a location works.
const PATIENCE: Duration = Duration::from_secs(25);

pub struct Engine {
    data: PathBuf,
    system: Box<dyn System>,
    vault: Arc<Mutex<Vault>>,
    logins: Logins,
    speed: Speed,
    pace: Arc<Pace>,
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
        let speed = Speed::default();
        let pace = Pace::new(speed.clone(), store.settings()?);
        runtime.spawn(pace.clone().follow());
        Ok(Self {
            data: data.to_owned(),
            speed,
            pace,
            system,
            vault: Arc::new(Mutex::new(vault)),
            logins: Logins::new(),
            state: Mutex::new(State { store, examples, running: BTreeMap::new() }),
            runtime: Some(runtime),
        })
    }

    /// Whoever calls this has the person in front of it, on this computer. A browser here finds the way back to Mountli
    /// after a login, which a browser on another device does not.
    #[must_use]
    pub fn with_browser(mut self) -> Self {
        self.logins.browser = true;
        self
    }

    /// The page of a login that waits. The window knows only the number, and never opens an address of its own choice.
    pub fn login_page(&self, login: &str) -> Result<String> {
        self.logins.address(login)
    }

    /// The login of a location, and the way to store it again if it changes.
    fn login(&self, id: &str, provider: Provider) -> Result<(Secrets, Access)> {
        let secrets = lock(&self.vault).get(id)?;
        let keeper = InVault { vault: self.vault.clone(), id: id.to_owned() };
        let access = self.logins.kept_by(provider, Arc::new(keeper));
        Ok((secrets, Access { speed: self.speed.clone(), ..access }))
    }

    fn runtime(&self) -> Result<&Runtime> {
        self.runtime.as_ref().ok_or_else(|| Error::System("Mountli is ending".to_owned()))
    }

    /// Shows all locations. Opening the vault can show a question of the system, so this may take a while.
    pub fn start(&self) -> Result<()> {
        let mut all = lock(&self.state).store.locations()?;
        for saved in &mut all {
            if let Err(error) = self.move_login(saved) {
                tracing::warn!("a login stays in an address: {}", error.code());
            }
        }
        let known: Vec<&str> = all.iter().map(|saved| saved.id.as_str()).collect();
        if !self.data.as_os_str().is_empty() {
            locations::sweep(&self.data, &known);
        }
        self.system.only(&known);
        all.iter().filter(|saved| !saved.paused).try_for_each(|saved| self.run(saved))
    }

    /// Before this version, a login that somebody had written into the address stayed there.
    fn move_login(&self, saved: &mut Saved) -> Result<()> {
        let (mut secrets, mut moved) = (Secrets::default(), saved.clone());
        if moved.target.take_login(&mut secrets) {
            let mut vault = lock(&self.vault);
            secrets.0.extend(vault.get(&saved.id)?.0);
            vault.set(&saved.id, Some(secrets))?;
            drop(vault);
            lock(&self.state).store.set_location(&moved)?;
            // Only now. Until everything is written, the old address still has the login.
            *saved = moved;
        }
        Ok(())
    }

    /// Starts a location, or starts it again with what is new about it.
    fn run(&self, saved: &Saved) -> Result<()> {
        let login = self.login(&saved.id, saved.target.provider).and_then(|login| self.with_key(saved, login));
        let mut state = lock(&self.state);
        if let Some(old) = state.running.remove(&saved.id) {
            old.end()?;
        }
        let running = Running::start(&self.data, saved, login, &*self.system, self.runtime()?.handle());
        state.running.insert(saved.id.clone(), running);
        Ok(())
    }

    /// For a system with little memory, this opens an encrypted folder once, and keeps its key next to the password.
    fn with_key(&self, saved: &Saved, (mut secrets, access): (Secrets, Access)) -> Result<(Secrets, Access)> {
        let open = [VAULT, VAULT_KEY].iter().all(|name| secrets.get(name).is_empty());
        if !self.system.has_little_memory() || (open && saved.target.get(VAULT).is_empty()) {
            return Ok((secrets, access));
        }
        if secrets.get(VAULT_KEY).is_empty() {
            let key = self.runtime()?.block_on(async {
                let storage = Storage::with(&saved.target, &secrets, &access)?;
                let late = |_| mountli_storage::Error::Unreachable("it does not answer".to_owned());
                tokio::time::timeout(PATIENCE, storage.vault_key()).await.map_err(late)?
            })?;
            let mut vault = lock(&self.vault);
            // The login may have changed in the meantime.
            secrets = vault.get(&saved.id)?;
            secrets.0.extend(key.map(|key| (VAULT_KEY.to_owned(), key)));
            vault.set(&saved.id, Some(secrets.clone()))?;
        }
        secrets.0.retain(|name, _| ![VAULT, VAULT_SALT].contains(&name.as_str()));
        Ok((secrets, access))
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
                manage: true,
                local: !cfg!(any(target_os = "ios", target_os = "android")),
                save_money: self.system.knows_costs(),
                photos: self.system.has_photos(),
            },
            settings: state.store.settings()?,
            sign_in: SignIn { here: self.logins.browser, known: self.logins.known() },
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
                if settings.hours.is_some_and(|hours| hours.from.max(hours.to) >= 24 * 60) {
                    return Err(Error::Invalid { call: call.to_owned(), reason: "a day has 1440 minutes".to_owned() });
                }
                lock(&self.state).store.set_settings(&settings)?;
                self.pace.set(settings);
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
            "login.begin" if examples => return Err(Error::Examples),
            "photos.allowed" => return Ok(json!(self.system.sees_photos(read(call, "ask", params)?))),
            "login.begin" => {
                let form: Form = read(call, "form", params.clone())?;
                let id: Option<String> = read(call, "id", params)?;
                let (target, secrets) = self.complete(&form, id.as_deref())?;
                let (login, address) = self.logins.begin(self.runtime()?, &target, &secrets)?;
                return Ok(json!({ "login": login, "address": address }));
            }
            "login.state" => return Ok(json!(self.logins.state(&read::<String>(call, "login", params)?)?)),
            "login.cancel" => {
                self.logins.cancel(self.runtime()?, &read::<String>(call, "login", params)?);
                return Ok(Value::Null);
            }
            "files.versions" if examples => return Ok(json!(examples::versions())),
            "files.trash" if examples => return Ok(json!(examples::trash())),
            "files.recover" if examples => {
                let item: String = read(call, "item", params)?;
                let found = examples::trash().items.into_iter().find(|found| found.id == item);
                let path = |found: Trashed| format!("{}/{}", found.place.trim_end_matches('/'), found.name);
                return Ok(json!({ "path": found.map(path) }));
            }
            "files.space" if examples => {
                return Ok(json!({ "free": 431_000_000_000_u64, "total": 1_000_000_000_000_u64 }));
            }
            "files.find" if examples => {
                let text: String = read(call, "text", params)?;
                return Ok(json!(examples::found(&text)));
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
            "vault.create" => {
                let form: Form = read(call, "form", params.clone())?;
                let id: Option<String> = read(call, "id", params)?;
                self.create_vault(&form, id.as_deref())?;
                return Ok(Value::Null);
            }
            // The text of a file, in which the logins are encrypted with the password. Without one, they are not in it.
            "locations.export" => {
                let password: Option<String> = read(call, "password", params)?;
                return Ok(json!(self.export(password.as_deref())?));
            }
            "locations.import" => {
                let password: Option<String> = read(call, "password", params.clone())?;
                self.import(&read::<String>(call, "text", params)?, password.as_deref())?;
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
            "files.find" => {
                let text: String = read(call, "text", params.clone())?;
                let id: String = read(call, "id", params)?;
                let Answer::Found(found) = self.ask(&id, Wish::Find { text })? else {
                    return Err(locations::unexpected());
                };
                let found = found.into_iter().map(|(item, path)| Found {
                    folder: item.parent,
                    path,
                    entry: locations::entry(item),
                });
                return Ok(json!(found.collect::<Vec<_>>()));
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
            "files.create" => {
                let folder: Option<u64> = read(call, "folder", params.clone())?;
                let name: String = read(call, "name", params.clone())?;
                let wish = Wish::Create { folder: folder.unwrap_or(Files::ROOT), name };
                self.ask(&read::<String>(call, "id", params)?, wish)?;
            }
            "files.move" => {
                let id: u64 = read(call, "file", params.clone())?;
                let folder: Option<u64> = read(call, "folder", params.clone())?;
                let name: String = read(call, "name", params.clone())?;
                let wish = Wish::Move { id, folder: folder.unwrap_or(Files::ROOT), name };
                self.ask(&read::<String>(call, "id", params)?, wish)?;
            }
            "files.remove" => {
                let id: u64 = read(call, "file", params.clone())?;
                self.ask(&read::<String>(call, "id", params)?, Wish::Remove { id })?;
            }
            "files.versions" => {
                let id: u64 = read(call, "file", params.clone())?;
                let Answer::Versions(found) = self.ask(&read::<String>(call, "id", params)?, Wish::Versions { id })?
                else {
                    return Err(locations::unexpected());
                };
                return Ok(json!(found.into_iter().map(locations::version).collect::<Vec<_>>()));
            }
            "files.space" => {
                let Answer::Space(space) = self.ask(&read::<String>(call, "id", params)?, Wish::Space)? else {
                    return Err(locations::unexpected());
                };
                return Ok(json!(space));
            }
            "files.trash" => {
                let Answer::Trash(found) = self.ask(&read::<String>(call, "id", params)?, Wish::Trash)? else {
                    return Err(locations::unexpected());
                };
                return Ok(json!(locations::trash(found)));
            }
            "files.recover" => {
                let wish = Wish::Recover { id: read(call, "item", params.clone())? };
                let Answer::Recovered(path) = self.ask(&read::<String>(call, "id", params)?, wish)? else {
                    return Err(locations::unexpected());
                };
                return Ok(json!({ "path": path }));
            }
            "files.restore" => {
                let id: u64 = read(call, "file", params.clone())?;
                let version: String = read(call, "version", params.clone())?;
                self.ask(&read::<String>(call, "id", params)?, Wish::Restore { id, version })?;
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

    /// The folder in a location that gets the photos of this phone, and the photos about which nothing is left to do.
    pub fn photos(&self, id: &str) -> Result<(String, HashSet<String>)> {
        let store = &lock(&self.state).store;
        Ok((store.location(id)?.photos, store.photos(id)?))
    }

    /// The names that never go to this location.
    pub fn never(&self, id: &str) -> Result<Never> {
        Ok(Never::new(lock(&self.state).store.location(id)?.never))
    }

    /// From now on, the location has this photo. Or nobody wants it there, as long as the rules stay the same.
    pub fn add_photo(&self, id: &str, photo: &str, wanted: bool) -> Result<()> {
        lock(&self.state).store.add_photo(id, photo, wanted)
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
        let given = form.secrets.iter().filter(|(_, value)| !value.is_empty());
        let mut secrets = Secrets(given.map(|(name, value)| (name.clone(), value.clone())).collect());
        let options = form.options.iter().map(|(name, value)| (name.clone(), value.trim().to_owned()));
        let mut options: BTreeMap<_, _> = options.filter(|(_, value)| !value.is_empty()).collect();
        // The passwords of an encrypted folder are no login, so a login in the browser does not replace them.
        let mut passwords = [VAULT, VAULT_SALT].map(|name| secrets.0.remove(name));
        if let Some(number) = &form.login {
            let known = self.logins.result(number, form.provider)?;
            options.extend(known.options);
            secrets = known.secrets;
        }
        let mut target = Target { provider: form.provider, options };
        target.take_login(&mut secrets);
        // A new location is not stored yet.
        let old = id.map(|id| lock(&self.state).store.location(id)).transpose().ok().flatten();
        if let Some(mut old) = old {
            let mut known = lock(&self.vault).get(&old.id)?;
            old.target.take_login(&mut known);
            let [stored, second, key] = [VAULT, VAULT_SALT, VAULT_KEY].map(|name| known.0.remove(name));
            let unchanged = passwords.iter().all(Option::is_none);
            if target.may_use_login_of(&old.target) {
                // Both belong together. Whoever types the first one again also says whether there is a second one.
                if passwords[0].is_none() {
                    passwords = [stored, passwords[1].take().or(second)];
                }
                if target.get(VAULT).is_empty() {
                    for name in VAULT_OPTIONS.into_iter().chain([VAULT]) {
                        target.options.extend(
                            old.target.options.get_key_value(name).map(|(name, value)| (name.clone(), value.clone())),
                        );
                    }
                }
                // It belongs to this folder and to these passwords.
                if unchanged && target.same_files(&old.target) {
                    secrets.0.extend(key.map(|key| (VAULT_KEY.to_owned(), key)));
                }
                if form.login.is_none() {
                    for (name, value) in known.0 {
                        secrets.0.entry(name).or_insert(value);
                    }
                }
            } else if form.login.is_none() && secrets.0.is_empty() && !known.0.is_empty() {
                return Err(Error::Again);
            }
        }
        let [password, second] = passwords;
        if let Some(password) = password {
            // Says even without the password that the names on the server are encrypted.
            target.options.entry(VAULT.to_owned()).or_insert_with(|| CRYPTOMATOR.to_owned());
            secrets.0.insert(VAULT.to_owned(), password);
        }
        if target.get(VAULT) == RCLONE {
            secrets.0.extend(second.map(|second| (VAULT_SALT.to_owned(), second)));
        } else {
            target.options.retain(|name, _| !VAULT_OPTIONS.contains(&name.as_str()));
        }
        Ok((target, secrets))
    }

    /// Asks the server whether this location works. Changes nothing.
    fn test(&self, form: &Form, id: Option<&str>) -> Result<()> {
        let typed = [VAULT, VAULT_SALT].iter().any(|name| form.secrets.get(*name).is_some_and(|text| !text.is_empty()));
        let old = id.map(|id| lock(&self.state).store.location(id)).transpose().ok().flatten();
        let same =
            old.is_some_and(|old| self.complete(form, id).is_ok_and(|(target, _)| target.same_files(&old.target)));
        // An empty folder cannot tell whether a password of rclone is right. Somebody has to hear that once.
        self.ask_server(form, id, PATIENCE, async |storage| match same && !typed {
            true => storage.list("/").await.map(drop),
            false => storage.test().await,
        })
    }

    /// Turns an empty folder on the server into an encrypted one. The location itself is not stored yet.
    fn create_vault(&self, form: &Form, id: Option<&str>) -> Result<()> {
        // Giving up half way would leave half of one behind.
        self.ask_server(form, id, 4 * PATIENCE, async |storage| storage.create_vault().await)
    }

    fn ask_server(
        &self,
        form: &Form,
        id: Option<&str>,
        patience: Duration,
        question: impl AsyncFnOnce(Storage) -> mountli_storage::Result<()>,
    ) -> Result<()> {
        let (target, secrets) = self.complete(form, id)?;
        let access = match (&form.login, id) {
            (Some(number), _) => self.logins.access(target.provider, number),
            (None, Some(id)) => self.login(id, target.provider)?.1,
            (None, None) => Access::default(),
        };
        let answer = self.runtime()?.block_on(async {
            let storage = Storage::with(&target, &secrets, &access)?;
            let late = || mountli_storage::Error::Unreachable("it does not answer".to_owned());
            tokio::time::timeout(patience, question(storage)).await.unwrap_or_else(|_| Err(late()))
        });
        Ok(answer?)
    }

    fn add(&self, form: &Form) -> Result<()> {
        self.save(new_id()?, form, false)
    }

    fn export(&self, password: Option<&str>) -> Result<String> {
        let mut all = lock(&self.state).store.locations()?;
        let written = all.iter_mut().map(|saved| {
            let mut login = Secrets::default();
            saved.target.take_login(&mut login);
            login
        });
        let written: Vec<_> = written.collect();
        let secrets = password.map(|password| {
            let mut vault = lock(&self.vault);
            let found: Result<Vec<_>> = all
                .iter()
                .zip(written)
                .map(|(saved, mut login)| {
                    login.0.extend(vault.get(&saved.id)?.0);
                    // Every device gets it from the password.
                    login.0.remove(VAULT_KEY);
                    Ok(login)
                })
                .collect();
            Ok::<_, Error>((password, found?))
        });
        moving::write(all.iter().cloned().map(Place::from).collect(), secrets.transpose()?)
    }

    /// Adds every location that is not here yet. One without a login says itself what it needs.
    fn import(&self, text: &str, password: Option<&str>) -> Result<()> {
        for (place, mut secrets) in moving::read(text, password)? {
            let mut target = Target { provider: place.provider, options: place.options };
            target.take_login(&mut secrets);
            let here = lock(&self.state).store.locations()?;
            if here.iter().any(|saved| saved.target.same_files(&target) && saved.target.may_use_login_of(&target)) {
                continue;
            }
            let id = new_id()?;
            let name = self.free_name(&id, &place.name, &target)?;
            let never = names(&place.never)?;
            let Place { read_only, limit, everything, save_money, .. } = place;
            // Another device has other photos.
            let (paused, photos) = (false, String::new());
            let saved = Saved { id, name, target, read_only, paused, limit, never, everything, save_money, photos };
            lock(&self.vault).set(&saved.id, Some(secrets))?;
            lock(&self.state).store.set_location(&saved)?;
            self.run(&saved)?;
        }
        Ok(())
    }

    fn change(&self, id: &str, form: &Form) -> Result<()> {
        let old = lock(&self.state).store.location(id)?;
        self.save(id.to_owned(), form, old.paused)
    }

    fn save(&self, id: String, form: &Form, paused: bool) -> Result<()> {
        let (target, secrets) = self.complete(form, Some(&id))?;
        let never = names(&form.never)?;
        // Says at once what is missing.
        {
            let _inside = self.runtime()?.enter();
            Storage::new(&target, &secrets)?;
        }
        let name = self.free_name(&id, &form.name, &target)?;
        self.leave(&id, &target)?;
        let saved = Saved {
            id,
            name,
            target,
            read_only: form.read_only,
            paused,
            limit: form.limit,
            never,
            everything: form.everything,
            save_money: form.save_money,
            photos: if form.read_only { String::new() } else { folder(&form.photos)? },
        };
        lock(&self.vault).set(&saved.id, Some(secrets))?;
        lock(&self.state).store.set_location(&saved)?;
        if let Some(number) = &form.login {
            self.logins.used(number);
        }
        if paused { Ok(()) } else { self.run(&saved) }
    }

    /// With another folder, a location starts from the beginning. What was done in the old one, such as giving a folder
    /// another name, must never happen in the new one.
    fn leave(&self, id: &str, target: &Target) -> Result<()> {
        let mut state = lock(&self.state);
        match state.store.location(id) {
            Ok(old) if !old.target.same_files(target) => {
                self.nothing_waits(&state, &old)?;
                self.forget(&mut state, id)
            }
            _ => Ok(()),
        }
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
            self.nothing_waits(&state, &saved)?;
        }
        self.forget(&mut state, id)?;
        state.store.remove_location(id)?;
        drop(state);
        lock(&self.vault).set(id, None)
    }

    fn nothing_waits(&self, state: &State, saved: &Saved) -> Result<()> {
        // A location that is paused has to start once more, so that it can say what it has.
        let waiting = match state.running.get(&saved.id) {
            Some(running) => running.waiting()?,
            None => self.look_at(saved)?,
        };
        if waiting > 0 { Err(Error::Waiting(waiting)) } else { Ok(()) }
    }

    /// Takes the folder of a location away, with everything that is on this device.
    fn forget(&self, state: &mut State, id: &str) -> Result<()> {
        if let Some(running) = state.running.remove(id) {
            return running.remove(&self.data, id);
        }
        locations::clean(&locations::dir(&self.data, id));
        // While it is paused, a system may still show its folder.
        let all = state.store.locations()?;
        self.system.only(&all.iter().map(|saved| saved.id.as_str()).filter(|other| *other != id).collect::<Vec<_>>());
        Ok(())
    }

    /// How many changes a location has that is not running.
    fn look_at(&self, saved: &Saved) -> Result<usize> {
        let login = self.login(&saved.id, saved.target.provider);
        Running::start(&self.data, saved, login, &Nothing, self.runtime()?.handle()).waiting()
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
        let (secrets, access) = self.login(id, saved.target.provider)?;
        match self.files(id) {
            Ok(files) => {
                let storage = {
                    let _inside = self.runtime()?.enter();
                    Storage::with(&saved.target, &secrets, &access)?
                };
                files.set_storage(storage);
                Ok(())
            }
            Err(_) => self.run(&saved),
        }
    }
}

fn new_id() -> Result<String> {
    let mut number = [0_u8; 8];
    getrandom::fill(&mut number).map_err(|error| Error::System(error.to_string()))?;
    Ok(number.iter().map(|byte| format!("{byte:02x}")).collect())
}

/// A folder in a location, as its whole path. Nothing stays nothing.
fn folder(typed: &str) -> Result<String> {
    let names = typed.split('/').map(str::trim).filter(|name| !name.is_empty());
    let mut path = String::new();
    for name in names {
        if matches!(name, "." | "..") {
            return Err(mountli_storage::Error::Refused("this name is not possible".to_owned()).into());
        }
        path.push('/');
        path.push_str(name);
    }
    Ok(path)
}

/// The names that a person never wants to upload, without empty lines and repetitions.
fn names(patterns: &[String]) -> Result<Vec<String>> {
    let mut names: Vec<String> = Vec::new();
    for pattern in patterns.iter().map(|pattern| pattern.trim()).filter(|pattern| !pattern.is_empty()) {
        if let Some(reason) = Never::wrong(pattern) {
            return Err(Error::Pattern { pattern: pattern.to_owned(), reason });
        }
        if !names.iter().any(|known| known == pattern) {
            names.push(pattern.to_owned());
        }
    }
    Ok(names)
}

/// The login of a location that changes while it is used.
struct InVault {
    vault: Arc<Mutex<Vault>>,
    id: String,
}

impl Keeper for InVault {
    fn latest(&self) -> Option<String> {
        Some(lock(&self.vault).get(&self.id).ok()?.get("refresh").to_owned())
    }

    fn replace(&self, old: &str, new: &str) -> bool {
        let mut vault = lock(&self.vault);
        let Ok(mut secrets) = vault.get(&self.id) else { return false };
        login::renew(&mut secrets, old, new) && vault.set(&self.id, Some(secrets)).is_ok()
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
const KNOWN: [&str; 17] = [
    "conflict.decide",
    "files.create",
    "files.free",
    "files.keep",
    "files.move",
    "files.remove",
    "files.restore",
    "location.add",
    "location.change",
    "location.deletions",
    "location.pause",
    "location.remove",
    "location.retry",
    "location.test",
    "locations.export",
    "locations.import",
    "vault.create",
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

/// Whether a call brings a location in a folder of the computer that runs this. It reads the parameters with the same
/// types as the call itself, because JSON has more than one way to write the same thing.
pub fn asks_for_this_computer(params: &Value) -> bool {
    let form = params.get("form").and_then(|form| Form::deserialize(form).ok());
    let text = params.get("text").and_then(Value::as_str);
    let file = text.and_then(|text| serde_json::from_str::<moving::File>(text).ok());
    let places = file.iter().flat_map(|file| &file.locations).map(|place| place.provider);
    form.map(|form| form.provider).into_iter().chain(places).any(|provider| provider == Provider::Local)
}

fn read<T: DeserializeOwned>(call: &str, name: &str, mut params: Value) -> Result<T> {
    let value = params.get_mut(name).map(Value::take).unwrap_or_default();
    serde_json::from_value(value)
        .map_err(|e| Error::Invalid { call: call.to_owned(), reason: format!("{name:?}: {e}") })
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use mountli_testserver::{TestServer, accounts::Accounts};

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
        assert_eq!(
            after["settings"],
            json!({ "theme": "dark", "upload": 0, "download": 0, "hours": null, "quiet": false, "language": null })
        );
    }

    /// `src/lib/types.ts` counts on these names.
    #[test]
    fn the_interface_gets_the_shape_it_knows() {
        let engine = Engine::with_examples().unwrap();
        let overview = engine.call("overview", Value::Null).unwrap();
        let cloud = &overview["locations"][0];
        assert_eq!(cloud["provider"], "webdav");
        assert_eq!((&cloud["readOnly"], &cloud["trash"]), (&json!(false), &json!(true)));
        let trash = engine.call("files.trash", json!({ "id": "cloud" })).unwrap();
        let (item, more) = (&trash["items"][1], &trash["more"]);
        assert_eq!((&item["kind"], &item["place"], more), (&json!("folder"), &json!("/Pictures"), &json!(false)));
        assert!(item["deleted"].is_u64() && item["size"].is_u64(), "{item}");
        let back = engine.call("files.recover", json!({ "id": "cloud", "item": item["id"] })).unwrap();
        assert_eq!(back, json!({ "path": "/Pictures/Site visit" }));
        assert_eq!(cloud["waiting"]["changes"], 2);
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
        assert_eq!(code("settings.set", json!({ "settings": { "hours": { "from": 0, "to": 1440 } } })), "invalid");
        assert_eq!(code("examples.show", json!("on")), "invalid");
    }

    /// A system that says when the network costs money.
    struct Mobile(tokio::sync::watch::Sender<bool>);

    impl System for Mobile {
        fn costly(&self) -> Option<tokio::sync::watch::Receiver<bool>> {
            Some(self.0.subscribe())
        }

        fn show(
            &self,
            _: crate::system::Setup<'_>,
            _: &tokio::runtime::Handle,
        ) -> std::result::Result<Box<dyn crate::system::Shown>, String> {
            Ok(Box::new(Nothing))
        }
    }

    #[test]
    fn changes_wait_while_the_network_costs_money() {
        let (server, dir) = (TestServer::local().unwrap(), tempfile::tempdir().unwrap());
        let network = tokio::sync::watch::channel(true).0;
        let safe = Box::new(KeyFile(dir.path().join("vault.key")));
        let engine = Engine::open(dir.path(), Box::new(Mobile(network.clone())), safe).unwrap();
        engine.start().unwrap();
        assert!(engine.overview().unwrap().can.save_money);
        for (name, file, saves) in [("Saves", "later.txt", true), ("Spends", "now.txt", false)] {
            let mut form = form(&server);
            (form["name"], form["saveMoney"]) = (json!(name), json!(saves));
            let added = engine.call("location.add", json!({ "form": form })).unwrap();
            let place = added["locations"].as_array().unwrap().iter().find(|place| place["name"] == name).unwrap();
            assert_eq!(place["saveMoney"], saves);
            drop(engine.files(place["id"].as_str().unwrap()).unwrap().create_file(Files::ROOT, file).unwrap());
        }
        let here = |path: &str| {
            for _ in 0..200 {
                if server.control.read(path).is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("{path} never arrives");
        };
        here("/now.txt");
        let waits = until(&engine, |saves| saves.waiting.saving);
        assert_eq!((waits.waiting.changes, waits.place), (1, crate::Place::Sending));
        assert!(server.control.read("/later.txt").is_none());
        network.send_replace(false);
        here("/later.txt");
        assert!(!until(&engine, |saves| saves.waiting.changes == 0).waiting.saving);
    }

    #[test]
    fn some_names_are_never_uploaded() {
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let engine = open(dir.path());
        let with = |never: Value| {
            let mut form = form(&server);
            form["never"] = never;
            form
        };
        let wrong =
            |never| json!(engine.call("location.add", json!({ "form": with(never) })).unwrap_err())["code"].clone();
        assert_eq!(wrong(json!(["a/b"])), "pattern");
        assert_eq!(wrong(json!(["*"])), "pattern");
        let form = with(json!([" node_modules ", "", "*.iso", "*.iso"]));
        let added = engine.call("location.add", json!({ "form": form })).unwrap();
        assert_eq!(added["locations"][0]["never"], json!(["node_modules", "*.iso"]));
        let id = added["locations"][0]["id"].as_str().unwrap().to_owned();
        assert!(engine.files(&id).unwrap().stays_here("Linux.ISO"));
        drop(engine);
        let engine = open(dir.path());
        assert!(engine.files(&id).unwrap().stays_here("node_modules"));
        // The form always has all of them, so this means none.
        let changed = engine.call("location.change", json!({ "id": id, "form": with(json!([])) })).unwrap();
        assert_eq!(changed["locations"][0]["never"], json!([]));
        assert!(!engine.files(&id).unwrap().stays_here("node_modules"));
    }

    #[test]
    fn all_locations_move_to_another_computer() {
        let (server, first, second) =
            (TestServer::empty().unwrap(), tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        server.control.write("/Letter.txt", "hello");
        let engine = open(first.path());
        let mut form = form(&server);
        (form["never"], form["readOnly"], form["limit"]) = (json!(["*.iso"]), json!(true), json!(5_000_000_000_u64));
        engine.call("location.add", json!({ "form": form })).unwrap();
        let text = engine.call("locations.export", json!({ "password": "correct horse" })).unwrap();
        let plain = engine.call("locations.export", json!({})).unwrap();
        assert!(!text.to_string().contains("secret") && !plain.to_string().contains("secret"));
        drop(engine);

        let engine = open(second.path());
        let code = |params| json!(engine.call("locations.import", params).unwrap_err())["code"].clone();
        assert_eq!(code(json!({ "text": text })), "file-password");
        assert_eq!(code(json!({ "text": text, "password": "correct house" })), "file-password-wrong");
        assert_eq!(code(json!({ "text": "{}" })), "file-unknown");
        let params = json!({ "text": text, "password": "correct horse" });
        for _ in 0..2 {
            // The second time, everything is there already.
            let after = engine.call("locations.import", params.clone()).unwrap();
            let all = after["locations"].as_array().unwrap();
            assert_eq!(all.len(), 1);
            assert_eq!((&all[0]["name"], &all[0]["readOnly"]), (&json!("Cloud"), &json!(true)));
            assert_eq!((&all[0]["never"], &all[0]["space"]["limit"]), (&json!(["*.iso"]), &json!(5_000_000_000_u64)));
        }
        let id = engine.overview().unwrap().locations.remove(0).id;
        assert_eq!(engine.call("files.list", json!({ "id": id })).unwrap()["entries"][0]["name"], "Letter.txt");
        assert_eq!(engine.login(&id, Provider::WebDav).unwrap().0.get("password"), "secret");
    }

    /// Some people copy an address that has the login in it. An address is shown, and goes into files without logins.
    #[test]
    fn a_login_does_not_stay_in_an_address() {
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let engine = open(dir.path());
        let with_login = server.address().replace("://", "://anna:hunter%402@");
        let form = json!({ "name": "Cloud", "provider": "webdav", "options": { "address": with_login } });
        let added = engine.call("location.add", json!({ "form": form })).unwrap();
        let id = added["locations"][0]["id"].as_str().unwrap().to_owned();
        let clean = |engine: &Engine| {
            let (all, file) = (engine.call("overview", json!({})), engine.call("locations.export", json!({})));
            assert!(!all.unwrap().to_string().contains("hunter") && !file.unwrap().to_string().contains("hunter"));
            let target = lock(&engine.state).store.location(&id).unwrap().target;
            assert_eq!(target.get("user"), "anna");
            assert_eq!(engine.login(&id, Provider::WebDav).unwrap().0.get("password"), "hunter@2");
        };
        clean(&engine);
        // An earlier version has left it there.
        let mut old = lock(&engine.state).store.location(&id).unwrap();
        old.target.options = [("address".to_owned(), with_login)].into();
        lock(&engine.state).store.set_location(&old).unwrap();
        lock(&engine.vault).set(&id, None).unwrap();
        assert!(!engine.call("locations.export", json!({})).unwrap().to_string().contains("hunter"));
        drop(engine);
        let engine = open(dir.path());
        engine.start().unwrap();
        clean(&engine);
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
        server.control.limit(70, 30);
        assert_eq!(engine.call("files.space", json!({ "id": id })).unwrap(), json!({ "free": 70, "total": 100 }));
        let found = engine.call("files.find", json!({ "id": id, "text": "LETTER" })).unwrap();
        assert_eq!((&found[0]["id"], &found[0]["path"]), (&letter, &json!("/")), "{found}");
        assert_eq!(engine.call("files.find", json!({ "id": id, "text": "nothing" })).unwrap(), json!([]));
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
        // The server has the folder a moment before its answer is here.
        until(&engine, |location| location.waiting.changes == 0);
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
    fn a_password_never_follows_to_another_server() {
        let (server, other) = (TestServer::empty().unwrap(), TestServer::empty().unwrap());
        let dir = tempfile::tempdir().unwrap();
        let engine = open(dir.path());
        let added = engine.call("location.add", json!({ "form": form(&server) })).unwrap();
        let id = added["locations"][0]["id"].as_str().unwrap().to_owned();
        let mut changed = form(&other);
        changed["secrets"] = json!({});
        for call in ["location.test", "location.change"] {
            let refused = json!(engine.call(call, json!({ "id": id, "form": changed })).unwrap_err());
            assert_eq!(refused["code"], "login-again", "{call}");
        }
        assert_eq!(other.control.listed(), 0);
        engine.call("location.change", json!({ "id": id, "form": form(&other) })).unwrap();
        // Another folder on the same server needs no password.
        changed["options"]["folder"] = json!("/photos");
        engine.call("location.change", json!({ "id": id, "form": changed })).unwrap();
        assert_eq!(engine.vault.lock().unwrap().get(&id).unwrap().get("password"), "secret");
    }

    /// A form with the password of an encrypted folder.
    fn secret_form(server: &TestServer, password: &str) -> Value {
        let mut form = form(server);
        form["secrets"]["vault"] = json!(password);
        form
    }

    /// Hands every location over to somebody with little memory, who notes the secrets and never takes one.
    #[derive(Clone, Default)]
    struct Small(Arc<Mutex<Vec<Secrets>>>);

    impl System for Small {
        fn has_little_memory(&self) -> bool {
            true
        }

        fn hand_over(
            &self,
            order: crate::system::Order<'_>,
        ) -> Option<std::result::Result<crate::system::HandedOver, String>> {
            self.0.lock().unwrap().push(order.secrets.clone());
            Some(Err("it takes nothing".to_owned()))
        }

        fn show(
            &self,
            _: crate::system::Setup<'_>,
            _: &tokio::runtime::Handle,
        ) -> std::result::Result<Box<dyn crate::system::Shown>, String> {
            Ok(Box::new(Nothing))
        }
    }

    #[test]
    fn somebody_with_little_memory_gets_the_key_and_never_the_password() {
        let password = mountli_testserver::password();
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let small = Small::default();
        let safe = || Box::new(KeyFile(dir.path().join("vault.key")));
        let engine = Engine::open(dir.path(), Box::new(small.clone()), safe()).unwrap();
        let mut form = secret_form(&server, &password);
        engine.call("vault.create", json!({ "form": form })).unwrap();
        let added = engine.call("location.add", json!({ "form": form })).unwrap();
        let id = added["locations"][0]["id"].as_str().unwrap().to_owned();
        let last = || small.0.lock().unwrap().last().cloned().unwrap();
        let key = last().get(VAULT_KEY).to_owned();
        assert!(!key.is_empty() && !added.to_string().contains(&key));
        assert_eq!((last().get("password"), last().get(VAULT)), ("secret", ""));

        // It stays as long as nobody changes what it belongs to, also without a network.
        (form["secrets"], form["name"]) = (json!({}), json!("Secret"));
        server.control.fall_silent();
        engine.call("location.change", json!({ "id": id, "form": form })).unwrap();
        drop(engine);
        let engine = Engine::open(dir.path(), Box::new(small.clone()), safe()).unwrap();
        engine.start().unwrap();
        assert_eq!(small.0.lock().unwrap().len(), 3);
        assert_eq!(last().get(VAULT_KEY), key);
        assert_eq!(engine.login(&id, Provider::WebDav).unwrap().0.get(VAULT), password);
        server.control.come_back();

        // In another folder, there is another vault.
        form["options"]["folder"] = json!("Other");
        form["secrets"] = json!({ "vault": password });
        form["secrets"]["password"] = json!("secret");
        engine.call("vault.create", json!({ "form": form })).unwrap();
        engine.call("location.add", json!({ "form": form })).unwrap();
        let other = last().get(VAULT_KEY).to_owned();
        assert!(!other.is_empty() && other != key);

        // A file with the locations is for other devices, which find it out by themselves.
        let text = engine.call("locations.export", json!({ "password": "correct horse" })).unwrap();
        let read = moving::read(text.as_str().unwrap(), Some("correct horse")).unwrap();
        assert_eq!((read[0].1.get(VAULT), read[0].1.get(VAULT_KEY)), (password.as_str(), ""));
    }

    #[test]
    fn an_encrypted_folder_is_created_and_used() {
        let (password, another) = (mountli_testserver::password(), mountli_testserver::password());
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let engine = open(dir.path());
        let ask = |call: &str, form: &Value| engine.call(call, json!({ "form": form }));
        let code = |answer: Result<Value>| json!(answer.unwrap_err())["code"].clone();
        let form = secret_form(&server, &password);
        // Nothing is created before a person says so.
        assert_eq!(code(ask("location.test", &form)), "vault-empty");
        assert!(server.control.all().is_empty());
        assert_eq!(code(ask("vault.create", &secret_form(&server, &password[..5]))), "vault-unusable");
        assert_eq!(ask("vault.create", &form).unwrap(), Value::Null);
        ask("location.test", &form).unwrap();
        let wrong = json!(ask("location.test", &secret_form(&server, &another)).unwrap_err());
        assert_eq!(wrong["code"], "vault-password");
        assert!(!wrong.to_string().contains(&another), "{wrong}");

        let added = ask("location.add", &form).unwrap();
        assert!(!added.to_string().contains(&password), "{added}");
        let location = &added["locations"][0];
        assert_eq!(location["options"]["vault"], "cryptomator");
        let id = location["id"].as_str().unwrap().to_owned();
        drop(engine.files(&id).unwrap().create_folder(Files::ROOT, "Taxes").unwrap());
        for _ in 0..200 {
            if server.control.all().keys().any(|path| path.ends_with("/dir.c9r")) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let there = server.control.all();
        assert!(there.keys().any(|path| path.ends_with("/dir.c9r")));
        assert!(!there.keys().any(|path| path.contains("Taxes")));

        // Somebody changes the name later and types no password again.
        let mut later = form.clone();
        later["secrets"] = json!({});
        later["name"] = json!("Secret");
        engine.call("location.test", json!({ "id": id, "form": later })).unwrap();
        let changed = engine.call("location.change", json!({ "id": id, "form": later })).unwrap();
        assert_eq!(changed["locations"][0]["options"]["vault"], "cryptomator");
        assert_eq!(engine.vault.lock().unwrap().get(&id).unwrap().get("vault"), password);
        // Without the encryption, the same folder has other names.
        let mut plain = form.clone();
        plain["secrets"] = json!({ "password": "secret" });
        let added = ask("location.add", &plain).unwrap();
        let plain_id = added["locations"][1]["id"].as_str().unwrap().to_owned();
        let names = || {
            let listing = engine.call("files.list", json!({ "id": plain_id, "folder": Files::ROOT })).unwrap();
            let entries = listing["entries"].as_array().unwrap().clone();
            entries.iter().map(|entry| entry["name"].as_str().unwrap().to_owned()).collect::<Vec<_>>()
        };
        assert!(names().contains(&"masterkey.cryptomator".to_owned()));
        let changed = json!({ "id": plain_id, "form": secret_form(&server, &password) });
        engine.call("location.change", changed).unwrap();
        assert_eq!(names(), ["Taxes"]);
        // Another server hears neither the login nor anything that was written with the password.
        let other = TestServer::empty().unwrap();
        later["options"]["address"] = json!(other.address());
        later["secrets"] = json!({ "vault": password });
        assert_eq!(code(engine.call("location.test", json!({ "id": id, "form": later }))), "login-again");
        assert_eq!(other.control.listed(), 0);
    }

    #[test]
    fn a_folder_in_the_format_of_rclone_keeps_its_passwords_and_settings() {
        let (password, second) = (mountli_testserver::password(), mountli_testserver::password());
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let engine = open(dir.path());
        let code = |answer: Result<Value>| json!(answer.unwrap_err())["code"].clone();
        let mut form = secret_form(&server, &password);
        form["secrets"]["vaultSalt"] = json!(second);
        form["options"]["vault"] = json!("rclone");
        form["options"]["vaultFolders"] = json!("off");
        // Nothing in an empty folder can tell whether the passwords are right. That stays so, and is no obstacle.
        for call in ["location.test", "vault.create", "location.test"] {
            let answer = engine.call(call, json!({ "form": form }));
            match call {
                "vault.create" => assert_eq!(answer.unwrap(), Value::Null),
                _ => assert_eq!(code(answer), "vault-empty"),
            }
        }
        let added = engine.call("location.add", json!({ "form": form })).unwrap();
        for password in [&password, &second] {
            assert!(!added.to_string().contains(password), "{added}");
        }
        let id = added["locations"][0]["id"].as_str().unwrap().to_owned();
        let stored = || {
            let (store, secrets) = (lock(&engine.state), lock(&engine.vault).get(&id).unwrap());
            let target = store.store.location(&id).unwrap().target;
            let options = ["vault", "vaultFolders"].map(|name| target.get(name).to_owned());
            (options, ["vault", "vaultSalt"].map(|name| secrets.get(name).to_owned()))
        };
        let both = || [password.clone(), second.clone()];
        assert_eq!(stored(), (["rclone".to_owned(), "off".to_owned()], both()));

        // Somebody changes the name later and types no password again. The form may say the settings again, or not.
        for options in [form["options"].clone(), json!({ "address": server.address() })] {
            let mut later = form.clone();
            later["secrets"] = json!({});
            later["options"] = options;
            let answer = engine.call("location.test", json!({ "id": id, "form": later }));
            assert!(answer.is_ok(), "the folder is still empty, and nobody has to hear that again: {answer:?}");
            engine.call("location.change", json!({ "id": id, "form": later })).unwrap();
            assert_eq!(stored(), (["rclone".to_owned(), "off".to_owned()], both()));
        }

        let files = engine.files(&id).unwrap();
        drop(files.create_folder(Files::ROOT, "Taxes").unwrap());
        drop(files.create_file(Files::ROOT, "Letter.txt").unwrap());
        let sealed = |path: &String| path.len() == 27 && !path.contains("Letter");
        // The two do not have to arrive in this order.
        let arrived = || {
            let there = server.control.all();
            there.contains_key("/Taxes") && there.keys().any(sealed)
        };
        for _ in 0..200 {
            if arrived() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(arrived(), "{:?}", server.control.all());

        // Whoever types the first password again also says whether there is a second one.
        let test = |secrets: Value| {
            let mut later = form.clone();
            later["secrets"] = secrets;
            engine.call("location.test", json!({ "id": id, "form": later }))
        };
        test(json!({ "vaultSalt": second })).unwrap();
        test(json!({ "vault": password, "vaultSalt": second })).unwrap();
        assert_eq!(code(test(json!({ "vault": password }))), "vault-password");
        assert_eq!(code(test(json!({ "vaultSalt": "another" }))), "vault-password");
        // Another server hears nothing that was written with the passwords.
        drop(files);
        let other = TestServer::empty().unwrap();
        form["options"]["address"] = json!(other.address());
        form["secrets"] = json!({ "password": "secret" });
        engine.call("location.change", json!({ "id": id, "form": form })).unwrap();
        assert_eq!(stored().1, [String::new(), String::new()]);
        // The settings of rclone mean nothing for Cryptomator.
        form["secrets"] = json!({ "password": "secret", "vault": password, "vaultSalt": second });
        form["options"]["vault"] = json!("cryptomator");
        engine.call("location.change", json!({ "id": id, "form": form })).unwrap();
        assert_eq!(stored(), (["cryptomator".to_owned(), String::new()], [password.clone(), String::new()]));
    }

    #[test]
    fn a_login_in_the_browser_keeps_the_password_of_the_encrypted_folder() {
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let engine = open(dir.path());
        let sign_in = |form: &Value| {
            let begun = engine.call("login.begin", json!({ "form": form })).unwrap();
            server.control.confirm(begun["address"].as_str().unwrap());
            assert_eq!(ended(&engine, &begun["login"])["state"], "done");
            begun["login"].clone()
        };
        let mut form = cloud_form(&server);
        // The folder with the files of this person is not empty.
        form["options"]["folder"] = json!("/Secret");
        form["secrets"] = json!({ "vault": "a public password" });
        let login = sign_in(&form);
        engine.call("vault.create", with_login(form.clone(), &login)).unwrap();
        let added = engine.call("location.add", with_login(form.clone(), &login)).unwrap();
        let location = &added["locations"][0];
        let id = location["id"].as_str().unwrap().to_owned();
        let stored = || engine.vault.lock().unwrap().get(&id).unwrap();
        let first = stored();
        assert_eq!(first.get("vault"), "a public password");
        assert!(!first.get("password").is_empty());

        let mut again = json!({ "name": "Cloud", "provider": "webdav", "options": location["options"] });
        let login = sign_in(&again);
        again = with_login(again, &login);
        again["id"] = json!(id);
        engine.call("location.test", again.clone()).unwrap();
        engine.call("location.change", again).unwrap();
        assert_eq!(stored().get("vault"), "a public password");
        assert_ne!(stored().get("password"), first.get("password"));
    }

    #[test]
    fn another_folder_starts_from_the_beginning() {
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let paths = || server.control.all().into_keys().collect::<Vec<_>>();
        for folder in ["/old", "/old/Letters", "/new", "/new/Letters"] {
            server.control.create_folder(folder);
        }
        for number in 0..30 {
            server.control.write(&format!("/old/{number}.txt"), "old");
        }
        let engine = open(dir.path());
        let mut form = form(&server);
        form["options"]["folder"] = json!("/old");
        let added = engine.call("location.add", json!({ "form": form })).unwrap();
        let id = added["locations"][0]["id"].as_str().unwrap().to_owned();
        let entries = || {
            let listing = engine.call("files.list", json!({ "id": id, "folder": Files::ROOT })).unwrap();
            listing["entries"].as_array().unwrap().clone()
        };
        assert_eq!(entries().len(), 31);

        // What was meant for the old folder never happens to the new one.
        server.control.fall_silent();
        let letters = entries().iter().find(|entry| entry["name"] == "Letters").unwrap()["id"].as_u64().unwrap();
        engine.files(&id).unwrap().rename(letters, Files::ROOT, "Old letters", false).unwrap();
        form["options"]["folder"] = json!("/new");
        let change = || engine.call("location.change", json!({ "id": id, "form": form }));
        assert_eq!(json!(change().unwrap_err())["code"], "waiting");
        server.control.come_back();
        for _ in 0..200 {
            if paths().contains(&"/old/Old letters".to_owned()) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        let before = paths();
        std::thread::sleep(Duration::from_millis(300));
        change().unwrap();
        assert_eq!(entries().iter().map(|entry| entry["name"].clone()).collect::<Vec<_>>(), ["Letters"]);
        assert_eq!(engine.overview().unwrap().locations[0].problem, None);
        assert_eq!(paths(), before);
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

    /// Asks until the login is over, one way or the other.
    fn ended(engine: &Engine, login: &Value) -> Value {
        for _ in 0..200 {
            let state = engine.call("login.state", json!({ "login": login })).unwrap();
            if state["state"] != "waiting" {
                return state;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("the login never ends");
    }

    /// What a browser does: one request, and the whole answer.
    fn get(address: &str) -> String {
        let (host, path) = address.strip_prefix("http://").unwrap().split_once('/').unwrap();
        let mut stream = std::net::TcpStream::connect(host.replace("localhost", "127.0.0.1")).unwrap();
        write!(stream, "GET /{path} HTTP/1.1\r\nHost: {host}\r\n\r\n").unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        answer
    }

    fn cloud_form(server: &TestServer) -> Value {
        json!({ "name": "Cloud", "provider": "webdav", "options": { "address": server.address() } })
    }

    fn with_login(mut form: Value, login: &Value) -> Value {
        form["login"] = login.clone();
        json!({ "form": form })
    }

    #[test]
    fn a_nextcloud_is_added_without_typing_a_password() {
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let engine = open(dir.path());
        let form = cloud_form(&server);
        let begun = engine.call("login.begin", json!({ "form": form })).unwrap();
        let login = &begun["login"];
        assert!(begun["address"].as_str().unwrap().starts_with(&server.address()), "{begun}");
        assert_eq!(engine.login_page(login.as_str().unwrap()).unwrap(), begun["address"]);
        assert_eq!(engine.call("login.state", json!({ "login": login })).unwrap(), json!({ "state": "waiting" }));
        // Nobody can use it before a person has agreed.
        let early = json!(engine.call("location.add", with_login(form.clone(), login)).unwrap_err());
        assert_eq!(early["code"], "login-over");

        server.control.confirm(begun["address"].as_str().unwrap());
        // The interface hears who it is, and nothing else.
        assert_eq!(ended(&engine, login), json!({ "state": "done", "user": "anna@example.ch" }));
        engine.call("location.test", with_login(form.clone(), login)).unwrap();
        let added = engine.call("location.add", with_login(form.clone(), login)).unwrap();
        assert!(!added.to_string().contains("invented"), "{added}");
        let options = &added["locations"][0]["options"];
        assert_eq!(options["address"], format!("{}/remote.php/dav/files/anna", server.address()));
        let id = added["locations"][0]["id"].clone();
        let listing = engine.call("files.list", json!({ "id": id })).unwrap();
        assert_eq!(listing["entries"][0]["name"], "Welcome.txt");

        // It is used once. After a restart, the location still has it.
        assert_eq!(json!(engine.call("location.add", with_login(form, login)).unwrap_err())["code"], "login-over");
        engine.call("login.cancel", json!({ "login": login })).unwrap();
        drop(engine);
        let engine = open(dir.path());
        assert_eq!(engine.call("files.list", json!({ "id": id })).unwrap(), listing);
        assert_eq!(server.control.passwords(), 1);
    }

    #[test]
    fn a_nextcloud_cannot_send_a_person_to_somebody_else() {
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let engine = open(dir.path());
        let begin = || engine.call("login.begin", json!({ "form": cloud_form(&server) }));
        let evil = "http://evil.example";
        for (page, poll) in [(Some(evil), None), (None, Some(evil)), (Some("https://127.0.0.1:1"), None)] {
            server.control.lead_astray(page, poll);
            let refused = json!(begin().unwrap_err());
            assert_eq!(refused["code"], "address");
            assert!(!refused.to_string().contains("evil"), "{refused}");
        }
        server.control.lead_astray(None, None);
        begin().unwrap();
        // Something else than a Nextcloud.
        let nobody = TestServer::empty().unwrap();
        let wrong = json!({ "name": "", "provider": "webdav", "options": { "address": format!("{}/nothing", nobody.address()) } });
        assert_eq!(json!(engine.call("login.begin", json!({ "form": wrong })).unwrap_err())["code"], "address");
    }

    #[test]
    fn a_login_that_nobody_wants_any_more_is_over_and_given_back() {
        let (server, dir) = (TestServer::empty().unwrap(), tempfile::tempdir().unwrap());
        let mut engine = open(dir.path());
        let begin = |engine: &Engine| {
            let begun = engine.call("login.begin", json!({ "form": cloud_form(&server) })).unwrap();
            (begun["login"].clone(), begun["address"].as_str().unwrap().to_owned())
        };
        let code = |engine: &Engine, login: &Value| {
            json!(engine.call("login.state", json!({ "login": login })).unwrap_err())["code"].clone()
        };
        let (login, _) = begin(&engine);
        assert_eq!(engine.call("login.cancel", json!({ "login": login })).unwrap(), Value::Null);
        assert_eq!(code(&engine, &login), "login-over");
        assert!(engine.login_page(login.as_str().unwrap()).is_err());

        let (login, page) = begin(&engine);
        server.control.confirm(&page);
        ended(&engine, &login);
        assert_eq!(server.control.passwords(), 1);
        engine.call("login.cancel", json!({ "login": login })).unwrap();
        for _ in 0..100 {
            if server.control.passwords() == 0 {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(server.control.passwords(), 0);

        engine.logins.lasts = Duration::from_millis(100);
        let (login, _) = begin(&engine);
        let late = ended(&engine, &login);
        assert_eq!((&late["state"], &late["problem"]["code"]), (&json!("failed"), &json!("login-late")));
    }

    /// An engine for which an imitation takes the place of all three services.
    fn open_with(accounts: &Accounts, dir: &Path) -> Engine {
        let mut engine = Engine::open(dir, Box::new(Nothing), Box::new(KeyFile(dir.join("vault.key")))).unwrap();
        engine.logins.imitate(&accounts.address());
        engine.start().unwrap();
        engine.with_browser()
    }

    fn service_form(provider: &str) -> Value {
        json!({ "name": "Drive", "provider": provider, "options": { "client": "mountli" } })
    }

    #[test]
    fn a_service_is_added_through_its_own_page_and_survives_new_keys() {
        for provider in ["onedrive", "dropbox", "googledrive"] {
            let (accounts, dir) = (Accounts::start().unwrap(), tempfile::tempdir().unwrap());
            let engine = open_with(&accounts, dir.path());
            let begun = engine.call("login.begin", json!({ "form": service_form(provider) })).unwrap();
            let (login, page) = (&begun["login"], begun["address"].as_str().unwrap());
            let back = accounts.visit(page, true);

            // Somebody else on this computer knocks, and so does the browser itself, for its little picture.
            let (here, _) = back.split_once('?').unwrap();
            for wrong in ["?code=stolen&state=guessed", "?code=stolen", "?error=access_denied", "favicon.ico", ""] {
                let answer = get(&format!("{here}{wrong}"));
                assert!(answer.starts_with("HTTP/1.1 404") && !answer.contains("stolen"), "{answer}");
            }
            assert_eq!(engine.call("login.state", json!({ "login": login })).unwrap()["state"], "waiting");
            assert!(accounts.asked().is_empty(), "nothing may be traded for a wrong state");

            let answer = get(&back);
            assert!(answer.starts_with("HTTP/1.1 200") && answer.contains("go back to Mountli"), "{answer}");
            assert!(!answer.contains("invented"), "the page repeats nothing");
            assert_eq!(ended(&engine, login), json!({ "state": "done", "user": null }), "{provider}");
            // Nobody listens any more.
            let port = here.trim_end_matches('/').rsplit(':').next().unwrap().parse().unwrap();
            assert!(std::net::TcpStream::connect(("127.0.0.1", port)).is_err());

            // Every key works once in this imitation, so this fails if any of them gets lost on the way.
            let form = with_login(service_form(provider), login);
            let tried = engine.call("location.test", form.clone());
            tried.unwrap_or_else(|error| panic!("{provider}: {error}, {:?}", accounts.asked()));
            let added = engine.call("location.add", form).unwrap();
            assert!(!added.to_string().contains("invented"), "{added}");
            let id = added["locations"][0]["id"].clone();
            let list = |engine: &Engine| engine.call("files.list", json!({ "id": id })).unwrap();
            let entries = list(&engine)["entries"].clone();
            let names: Vec<_> = entries.as_array().unwrap().iter().map(|entry| entry["name"].clone()).collect();
            let all =
                if provider == "googledrive" { vec!["Ideas.gdoc.html", "Letter.txt"] } else { vec!["Letter.txt"] };
            assert_eq!(names, all, "{provider}");
            drop(engine);
            for _ in 0..2 {
                let engine = open_with(&accounts, dir.path());
                assert_eq!(list(&engine)["entries"], entries);
                assert_eq!(lock(&engine.vault).get(id.as_str().unwrap()).unwrap().get("refresh"), accounts.lasting());
            }
            let asked = accounts.asked();
            assert!(asked.iter().filter(|each| *each == "refresh_token").count() >= 3, "{asked:?}");
            assert!(!asked.iter().any(|each| each.ends_with("401")), "{asked:?}");
        }
    }

    #[test]
    fn a_library_of_sharepoint_needs_more_than_the_own_onedrive() {
        let (accounts, dir) = (Accounts::start().unwrap(), tempfile::tempdir().unwrap());
        let engine = open_with(&accounts, dir.path());
        let scope = |form: &Value| {
            let begun = engine.call("login.begin", json!({ "form": form })).unwrap();
            get(&accounts.visit(begun["address"].as_str().unwrap(), true));
            ended(&engine, &begun["login"]);
            (begun["address"].as_str().unwrap().contains("Sites.Read.All"), begun["login"].clone())
        };
        let own = service_form("onedrive");
        assert!(!scope(&own).0);
        let mut library = own.clone();
        library["options"]["site"] = json!("https://contoso.sharepoint.com/sites/Team/Our%20plans");
        let (more, login) = scope(&library);
        assert!(more);
        let added = engine.call("location.add", with_login(library, &login)).unwrap();
        assert_eq!(added["locations"][0]["address"], "contoso.sharepoint.com");
        let id = added["locations"][0]["id"].clone();
        let letter = || engine.call("files.list", json!({ "id": id })).unwrap()["entries"][0].clone();
        assert_eq!(letter()["name"], "Letter.txt");

        // What SharePoint made out of it comes back, and nobody gets a second version.
        let path = dir.path().join("new.docx");
        std::fs::write(&path, "PK, a letter").unwrap();
        let files = engine.files(id.as_str().unwrap()).unwrap();
        for _ in 0..3 {
            engine.runtime.as_ref().unwrap().block_on(async {
                let now = files.find(Files::ROOT, "Letter.txt").await.unwrap();
                files.take(now.id, now.edition, &path, std::time::SystemTime::now()).await.unwrap();
                files.finished().await.unwrap();
            });
            let start = std::time::Instant::now();
            while letter()["size"] != 33 {
                assert!(start.elapsed() < Duration::from_secs(20), "{}", letter());
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        assert_eq!(accounts.letter().len(), 5, "sent once each time: {:?}", accounts.letter());
    }

    #[test]
    fn an_earlier_version_comes_back_from_every_service() {
        for provider in ["onedrive", "dropbox", "googledrive"] {
            let (accounts, dir) = (Accounts::start().unwrap(), tempfile::tempdir().unwrap());
            let engine = open_with(&accounts, dir.path());
            let begun = engine.call("login.begin", json!({ "form": service_form(provider) })).unwrap();
            get(&accounts.visit(begun["address"].as_str().unwrap(), true));
            ended(&engine, &begun["login"]);
            let added = engine.call("location.add", with_login(service_form(provider), &begun["login"])).unwrap();
            assert_eq!(added["locations"][0]["versions"], true, "{provider}");
            let id = added["locations"][0]["id"].clone();
            let list = || engine.call("files.list", json!({ "id": id })).unwrap();
            let letter = || list()["entries"].as_array().unwrap().last().unwrap().clone();
            let file = letter()["id"].clone();
            let versions = || {
                let found = engine.call("files.versions", json!({ "id": id, "file": file }));
                found.unwrap_or_else(|error| panic!("{provider}: {error}, {:?}", accounts.asked()))
            };
            let found = versions();
            assert_eq!((found.as_array().unwrap().len(), &found[0]["size"]), (1, &json!(21)), "{provider}: {found}");

            let wish = json!({ "id": id, "file": file, "version": found[0]["id"] });
            let back = engine.call("files.restore", wish);
            back.unwrap_or_else(|error| panic!("{provider}: {error}, {:?}", accounts.asked()));
            assert_eq!(accounts.letter(), ["The very first letter", "Hello", "The very first letter"], "{provider}");
            assert_eq!(letter()["size"], 21, "{provider}");
            assert_eq!(versions().as_array().unwrap().len(), 2, "{provider}");
            let wish = json!({ "id": id, "file": file, "version": "made up" });
            assert_eq!(json!(engine.call("files.restore", wish).unwrap_err())["code"], "absent", "{provider}");
        }
    }

    #[test]
    fn what_was_deleted_comes_back_from_every_service_with_a_trash() {
        for provider in ["dropbox", "googledrive", "onedrive"] {
            let (accounts, dir) = (Accounts::start().unwrap(), tempfile::tempdir().unwrap());
            let engine = open_with(&accounts, dir.path());
            let begun = engine.call("login.begin", json!({ "form": service_form(provider) })).unwrap();
            get(&accounts.visit(begun["address"].as_str().unwrap(), true));
            ended(&engine, &begun["login"]);
            let added = engine.call("location.add", with_login(service_form(provider), &begun["login"])).unwrap();
            let id = added["locations"][0]["id"].clone();
            let trash = || engine.call("files.trash", json!({ "id": id }));
            let recover = |item: &Value| engine.call("files.recover", json!({ "id": id, "item": item }));
            if provider == "onedrive" {
                assert_eq!(added["locations"][0]["trash"], false);
                assert_eq!(json!(trash().unwrap_err())["code"], "no-trash");
                continue;
            }
            assert_eq!(added["locations"][0]["trash"], true, "{provider}");

            for (path, text) in [("/Work/Plan.txt", "Hello"), ("/Work/stays.txt", "x"), ("/stays.txt", "x")] {
                accounts.put(path, Some(text));
            }
            accounts.throw_away("/Work/Plan.txt");
            let found = trash().unwrap_or_else(|error| panic!("{provider}: {error}, {:?}", accounts.asked()));
            let item = &found["items"][0];
            assert_eq!((found["items"].as_array().unwrap().len(), &found["more"]), (1, &json!(false)), "{provider}");
            assert_eq!(item["deleted"].is_null(), provider == "googledrive", "{item}");
            let about =
                json!({ "name": item["name"], "kind": item["kind"], "place": item["place"], "size": item["size"] });
            assert_eq!(about, json!({ "name": "Plan.txt", "kind": "file", "place": "/Work", "size": 5 }), "{provider}");

            let back = recover(&item["id"]);
            let back = back.unwrap_or_else(|error| panic!("{provider}: {error}, {:?}", accounts.asked()));
            assert_eq!(back, json!({ "path": "/Work/Plan.txt" }), "{provider}");
            assert_eq!(accounts.there()["/Work/Plan.txt"].as_deref(), Some("Hello"), "{provider}");
            assert_eq!(trash().unwrap(), json!({ "items": [], "more": false }), "{provider}");
            assert_eq!(json!(recover(&json!("made up")).unwrap_err())["code"], "absent", "{provider}");
        }
    }

    #[test]
    fn a_no_in_the_browser_is_a_no() {
        let (accounts, dir) = (Accounts::start().unwrap(), tempfile::tempdir().unwrap());
        let engine = open_with(&accounts, dir.path());
        let begun = engine.call("login.begin", json!({ "form": service_form("googledrive") })).unwrap();
        let answer = get(&accounts.visit(begun["address"].as_str().unwrap(), false));
        assert!(answer.contains("Not signed in"), "{answer}");
        assert_eq!(ended(&engine, &begun["login"])["problem"]["code"], "login-declined");
        assert!(accounts.asked().is_empty());
    }

    #[test]
    fn a_secret_is_only_sent_if_there_is_one() {
        let (accounts, dir) = (Accounts::start().unwrap(), tempfile::tempdir().unwrap());
        let engine = open_with(&accounts, dir.path());
        accounts.want_secret("not so secret");
        let sign_in = |form: &Value| {
            let begun = engine.call("login.begin", json!({ "form": form })).unwrap();
            get(&accounts.visit(begun["address"].as_str().unwrap(), true));
            (ended(&engine, &begun["login"]), begun["login"].clone())
        };
        let mut form = service_form("googledrive");
        assert_eq!(sign_in(&form).0["problem"]["code"], "address");
        form["secrets"] = json!({ "client": "not so secret" });
        let (state, login) = sign_in(&form);
        assert_eq!(state["state"], "done");
        engine.call("location.test", with_login(service_form("googledrive"), &login)).unwrap();
    }

    #[test]
    fn what_a_service_takes_back_is_noticed() {
        let (accounts, dir) = (Accounts::start().unwrap(), tempfile::tempdir().unwrap());
        let engine = open_with(&accounts, dir.path());
        let sign_in = || {
            let begun = engine.call("login.begin", json!({ "form": service_form("dropbox") })).unwrap();
            get(&accounts.visit(begun["address"].as_str().unwrap(), true));
            ended(&engine, &begun["login"]);
            begun["login"].clone()
        };
        let login = sign_in();
        let added = engine.call("location.add", with_login(service_form("dropbox"), &login)).unwrap();
        let id = added["locations"][0]["id"].clone();
        let works = || engine.call("location.test", json!({ "form": service_form("dropbox"), "id": id }));
        works().unwrap();
        // The key for an hour ends early. Nobody has to hear about that.
        let files = engine.files(id.as_str().unwrap()).unwrap();
        accounts.end_key();
        engine.runtime().unwrap().block_on(files.list(Files::ROOT)).unwrap();
        // The whole login is taken back. Only a person can help.
        accounts.end_login();
        assert_eq!(json!(works().unwrap_err())["code"], "login");
        let login = sign_in();
        let mut form = with_login(service_form("dropbox"), &login);
        form["id"] = id.clone();
        engine.call("location.change", form).unwrap();
        works().unwrap();
    }

    #[test]
    fn a_page_cannot_come_back_from_another_computer() {
        let (accounts, dir) = (Accounts::start().unwrap(), tempfile::tempdir().unwrap());
        let mut engine = open_with(&accounts, dir.path());
        let begin = |engine: &Engine, form: Value| engine.call("login.begin", json!({ "form": form }));
        // Without a client ID, there is nothing to sign in with.
        let without = json!({ "name": "", "provider": "onedrive" });
        assert_eq!(json!(begin(&engine, without.clone()).unwrap_err())["code"], "address");
        assert_eq!(engine.overview().unwrap().sign_in, SignIn { here: true, known: vec![] });
        // A second login with the same service takes the place of the first one, because there is only one port.
        let first = begin(&engine, service_form("dropbox")).unwrap();
        begin(&engine, service_form("dropbox")).unwrap();
        assert!(engine.call("login.state", json!({ "login": first["login"] })).is_err());

        engine.logins.browser = false;
        assert_eq!(json!(begin(&engine, service_form("dropbox")).unwrap_err())["code"], "login-elsewhere");
        assert!(!engine.overview().unwrap().sign_in.here);
        let examples = Engine::with_examples().unwrap();
        assert_eq!(json!(begin(&examples, without).unwrap_err())["code"], "examples");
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
