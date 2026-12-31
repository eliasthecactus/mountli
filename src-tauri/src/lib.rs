//! The app: a window around the engine, on computers and on phones. It passes calls on and decides nothing itself.

use std::{error::Error, path::PathBuf};

use mountli_engine::Engine;
use serde_json::{Value, json};
use tauri::{App, Manager, State};

/// The engine, or the reason why there is none. The window shows the reason.
struct Opened(Result<Engine, Value>);

/// Runs on a thread of its own, because the engine may wait for the disk.
#[tauri::command(async)]
fn call(engine: State<'_, Opened>, name: &str, params: Value) -> Result<Value, Value> {
    let engine = engine.0.as_ref().map_err(Clone::clone)?;
    engine.call(name, params).map_err(|error| json!(error))
}

fn setup(app: &mut App) -> Result<(), Box<dyn Error>> {
    let dir = match own_dir() {
        Some(dir) => dir,
        None => app.path().app_data_dir()?,
    };
    app.manage(Opened(Engine::open(&dir).map_err(|error| {
        tracing::error!("{error}");
        json!(error)
    })));
    Ok(())
}

/// A folder of its own keeps a test away from the data of the person who runs it.
fn own_dir() -> Option<PathBuf> {
    std::env::var_os("MOUNTLI_DIR").map(PathBuf::from)
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let filter = tracing_subscriber::EnvFilter::try_from_env("MOUNTLI_LOG").unwrap_or_else(|_| "warn".into());
    tracing_subscriber::fmt().with_env_filter(filter).with_writer(std::io::stderr).init();

    let mut app = tauri::Builder::default();
    #[cfg(desktop)]
    if own_dir().is_none() {
        // A second start shows the window that is already open.
        app = app
            .plugin(tauri_plugin_single_instance::init(|app, _, _| {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.unminimize();
                    let _ = window.set_focus();
                }
            }))
            .plugin(tauri_plugin_window_state::Builder::default().build());
    }
    app = app.plugin(tauri_plugin_opener::init()).setup(setup).invoke_handler(tauri::generate_handler![call]);
    if let Err(error) = app.run(tauri::generate_context!()) {
        tracing::error!("Mountli cannot start: {error}");
        std::process::exit(1);
    }
}
