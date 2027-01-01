//! The app: a window around the engine, on computers and on phones. It passes calls on and decides nothing itself.

#[cfg(desktop)]
mod desktop;

use std::{error::Error, path::PathBuf, sync::Arc};

use mountli_engine::Engine;
use serde_json::{Value, json};
use tauri::{App, AppHandle, Manager, RunEvent};
use tauri_plugin_opener::OpenerExt;

/// The engine, or the reason why there is none. The window shows the reason.
struct Opened(Result<Arc<Engine>, Value>);

fn problem(message: &impl ToString) -> Value {
    json!({ "code": "system", "message": message.to_string() })
}

/// The engine may wait for the disk or for a server, so every call gets a thread of its own.
#[tauri::command]
async fn call(app: AppHandle, name: String, params: Value) -> Result<Value, Value> {
    let work = move || {
        let engine = app.state::<Opened>().0.clone()?;
        match name.as_str() {
            "folder.open" => open_folder(&app, &engine, &params),
            "login.open" => open_login(&app, &engine, &params),
            #[cfg(desktop)]
            "login.state" => {
                let state = engine.call(&name, params).map_err(|error| json!(error))?;
                // The person is in the browser, and the rest happens here.
                if state["state"] == "done" {
                    desktop::show(&app);
                }
                Ok(state)
            }
            #[cfg(desktop)]
            "login.start" => desktop::starts_at_login(&app, &params).map_err(|error| problem(&error)),
            _ => engine.call(&name, params).map_err(|error| json!(error)),
        }
    };
    tauri::async_runtime::spawn_blocking(work).await.map_err(|error| problem(&error))?
}

/// Only folders of locations can be opened, so the window says which location and not which folder.
fn open_folder(app: &AppHandle, engine: &Engine, params: &Value) -> Result<Value, Value> {
    let locations = engine.overview().map_err(|error| json!(error))?.locations;
    let location = locations.into_iter().find(|location| params["id"] == location.id.as_str());
    if let Some(folder) = location.and_then(|location| location.folder) {
        #[cfg(not(target_os = "ios"))]
        let opened = app.opener().open_path(folder, None::<&str>);
        // The Files app opens what comes after its own scheme.
        #[cfg(target_os = "ios")]
        let opened = tauri::Url::from_file_path(&folder).map_or(Ok(()), |url| {
            app.opener().open_url(url.as_str().replacen("file", "shareddocuments", 1), None::<&str>)
        });
        opened.map_err(|error| problem(&error))?;
    }
    Ok(Value::Null)
}

/// The same goes for the page of a login: the engine has checked its address, and the window cannot name another one.
fn open_login(app: &AppHandle, engine: &Engine, params: &Value) -> Result<Value, Value> {
    let page = engine.login_page(params["login"].as_str().unwrap_or_default()).map_err(|error| json!(error))?;
    app.opener().open_url(page, None::<&str>).map_err(|error| problem(&error))?;
    Ok(Value::Null)
}

fn setup(app: &mut App) -> Result<(), Box<dyn Error>> {
    let dir = match own_dir() {
        Some(dir) => dir,
        None => app.path().app_data_dir()?,
    };
    // On a phone, an app that is not in front sleeps and hears no browser.
    let ready = |engine: Engine| Arc::new(if cfg!(desktop) { engine.with_browser() } else { engine });
    let engine = mountli_system::open(&dir).map(ready).map_err(|error| {
        tracing::error!("{error}");
        json!(error)
    });
    if let Ok(engine) = &engine {
        // The system may ask for a password first, and the window should be there by then.
        let engine = engine.clone();
        std::thread::spawn(move || {
            if let Err(error) = engine.start() {
                tracing::error!("the locations cannot start: {}", error.code());
            }
        });
    }
    app.manage(Opened(engine));
    #[cfg(desktop)]
    if own_dir().is_none() {
        desktop::tray(app)?;
    }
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
        app = desktop::plugins(app);
    }
    app = app.plugin(tauri_plugin_opener::init()).setup(setup).invoke_handler(tauri::generate_handler![call]);
    let app = match app.build(tauri::generate_context!()) {
        Ok(app) => app,
        Err(error) => {
            tracing::error!("Mountli cannot start: {error}");
            std::process::exit(1);
        }
    };
    app.run(|app, event| {
        match event {
            RunEvent::Exit => {
                if let Ok(engine) = &app.state::<Opened>().0 {
                    engine.end();
                }
            }
            // A click on the icon in the Dock.
            #[cfg(target_os = "macos")]
            RunEvent::Reopen { .. } => desktop::show(app),
            _ => {}
        }
    });
}
