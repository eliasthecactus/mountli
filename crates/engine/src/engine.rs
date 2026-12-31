use std::{
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::{Error, Overview, Result, Settings, VERSION, examples, store::Store};

pub struct Engine {
    state: Mutex<State>,
}

struct State {
    store: Store,
    examples: bool,
}

impl Engine {
    /// Opens the data in this folder and keeps everybody else out until the engine is dropped.
    pub fn open(dir: &Path) -> Result<Self> {
        Ok(Self::new(Store::open(dir)?, false))
    }

    /// An engine with made-up locations that writes nothing to the disk.
    pub fn with_examples() -> Result<Self> {
        Ok(Self::new(Store::in_memory()?, true))
    }

    fn new(store: Store, examples: bool) -> Self {
        Self { state: Mutex::new(State { store, examples }) }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // A panic elsewhere cannot leave half a change behind, SQLite takes care of that.
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn overview(&self) -> Result<Overview> {
        let state = self.state();
        Ok(Overview {
            version: VERSION.to_owned(),
            examples: state.examples,
            settings: state.store.settings()?,
            locations: if state.examples { examples::locations() } else { Vec::new() },
        })
    }

    /// The one way in for every interface: the name of a call and its parameters as JSON.
    ///
    /// It may wait for the disk, so an asynchronous caller moves it to a thread of its own.
    pub fn call(&self, call: &str, params: Value) -> Result<Value> {
        match call {
            "overview" => {}
            "settings.set" => {
                let settings: Settings = read(call, "settings", params)?;
                self.state().store.set_settings(&settings)?;
            }
            "examples.show" => {
                let on: bool = read(call, "on", params)?;
                self.state().examples = on;
            }
            // The interface says that it is on the screen. The smoke test waits for this line.
            "ready" => {
                tracing::info!("interface ready");
                return Ok(Value::Null);
            }
            _ => return Err(Error::UnknownCall(call.to_owned())),
        }
        Ok(json!(self.overview()?))
    }
}

fn read<T: DeserializeOwned>(call: &str, name: &str, mut params: Value) -> Result<T> {
    let value = params.get_mut(name).map(Value::take).unwrap_or_default();
    serde_json::from_value(value)
        .map_err(|e| Error::Invalid { call: call.to_owned(), reason: format!("{name:?}: {e}") })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_device_has_no_locations() {
        let dir = tempfile::tempdir().unwrap();
        let overview = Engine::open(dir.path()).unwrap().overview().unwrap();
        assert!(overview.locations.is_empty() && !overview.examples);
    }

    #[test]
    fn examples_are_never_stored() {
        let dir = tempfile::tempdir().unwrap();
        let engine = Engine::open(dir.path()).unwrap();
        let shown = engine.call("examples.show", json!({ "on": true })).unwrap();
        assert_eq!(shown["locations"].as_array().unwrap().len(), 4);
        drop(engine);
        assert!(Engine::open(dir.path()).unwrap().overview().unwrap().locations.is_empty());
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
}
