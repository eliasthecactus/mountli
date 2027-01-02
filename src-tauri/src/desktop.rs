//! What only computers have: an icon in the menu bar, and folders that stay when the window is closed.

use std::{error::Error, io::Write, sync::Arc, time::Duration};

use mountli_engine::{Engine, Language, Notices};
use serde_json::{Value, json};
use tauri::{
    App, AppHandle, Builder, Manager, WindowEvent, Wry,
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

/// The system starts Mountli with this, and then no window appears.
const QUIET: &str = "--quiet";
/// How often somebody looks for news. A conflict is not in a hurry.
const LOOK: Duration = Duration::from_secs(5);

pub fn plugins(app: Builder<Wry>) -> Builder<Wry> {
    let flags = tauri_plugin_window_state::StateFlags::all() - tauri_plugin_window_state::StateFlags::VISIBLE;
    // A second start shows the window that is already open.
    app.plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_window_state::Builder::default().with_state_flags(flags).build())
        .plugin(tauri_plugin_autostart::Builder::new().arg(QUIET).build())
        .plugin(tauri_plugin_notification::init())
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
}

pub fn show(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

/// The language that a person has chosen, or else the one of the system.
fn language(chosen: Option<Language>) -> Language {
    chosen.unwrap_or_else(|| sys_locale::get_locale().map_or_else(Language::default, |name| Language::of(&name)))
}

/// What can be clicked in the menu of the icon, and how it is called in English.
struct Words([(MenuItem<Wry>, &'static str); 2]);

/// Says the menu in the language that is chosen now.
pub fn speak(app: &AppHandle, engine: &Engine) {
    let (Some(words), Ok(overview)) = (app.try_state::<Words>(), engine.overview()) else { return };
    let language = language(overview.settings.language);
    for (item, english) in &words.0 {
        let _ = item.set_text(language.say(english, &[]));
    }
}

pub fn tray(app: &App) -> Result<(), Box<dyn Error>> {
    let item = |id: &str, english: &'static str| {
        MenuItem::with_id(app, id, english, true, None::<&str>).map(|item| (item, english))
    };
    let words = Words([item("show", "Open Mountli")?, item("quit", "Quit Mountli")?]);
    let [(show_item, _), (quit_item, _)] = &words.0;
    let menu = Menu::with_items(app, &[show_item, &PredefinedMenuItem::separator(app)?, quit_item])?;
    app.manage(words);
    let tray = TrayIconBuilder::with_id("main");
    // A Mac paints the icon in the colour of the menu bar, the others show it as it is.
    #[cfg(target_os = "macos")]
    let tray = tray.icon_templated(Image::from_bytes(include_bytes!("../icons/tray.png"))?);
    #[cfg(not(target_os = "macos"))]
    let tray = tray.icon(Image::from_bytes(include_bytes!("../icons/32x32.png"))?);
    tray.tooltip("Mountli")
        .menu(&menu)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show(app),
            "quit" => app.exit(0),
            _ => {}
        })
        .build(app)?;
    if std::env::args().any(|argument| argument == QUIET)
        && let Some(window) = app.get_webview_window("main")
    {
        window.hide()?;
    }
    Ok(())
}

/// Tells a person through the system what they should know, unless they are looking at the window already.
pub fn notices(app: &App, engine: Arc<Engine>) -> Result<(), Box<dyn Error>> {
    let app = app.handle().clone();
    let window = app.clone();
    app.notification().on_action(move |_| show(&window))?;
    std::thread::spawn(move || {
        let mut notices = Notices::default();
        loop {
            std::thread::sleep(LOOK);
            let Ok(overview) = engine.overview() else { continue };
            let looking = app.get_webview_window("main").is_some_and(|window| window.is_focused().unwrap_or(false));
            // They are remembered as said in any case.
            let found = notices.look(&overview, language(overview.settings.language));
            if looking || overview.settings.quiet {
                continue;
            }
            for notice in found {
                let shown = app.notification().builder().title(notice.title).body(notice.text).show();
                if shown.is_err() {
                    tracing::warn!("the system does not show notices");
                }
            }
        }
    });
    Ok(())
}

/// Whether Mountli starts with the computer. With `on`, this is changed first.
pub fn starts_at_login(app: &AppHandle, params: &Value) -> Result<Value, Box<dyn Error>> {
    // A test has its own folder and must not change anything else.
    let Some(start) = app.try_state::<tauri_plugin_autostart::AutoLaunchManager>() else { return Ok(Value::Null) };
    match params["on"].as_bool() {
        Some(true) => start.enable()?,
        Some(false) if start.is_enabled()? => start.disable()?,
        _ => {}
    }
    Ok(json!(app.autolaunch().is_enabled()?))
}

/// Writes all locations into a file that another computer can read, and shows it. The window gets only its place.
pub fn save_locations(app: &AppHandle, engine: &Engine, params: &Value) -> Result<Value, Value> {
    let content = engine.call("locations.export", params.clone()).map_err(|error| json!(error))?;
    let wrong = |error: &dyn std::fmt::Display| crate::problem(&error.to_string());
    let paths = app.path();
    let folder = crate::own_dir().map_or_else(|| paths.download_dir().or_else(|_| paths.home_dir()), Ok);
    let folder = folder.map_err(|error| wrong(&error))?;
    let names = std::iter::once("Mountli locations.json".to_owned())
        .chain((2..100).map(|number| format!("Mountli locations {number}.json")));
    for path in names.map(|name| folder.join(name)) {
        match std::fs::File::create_new(&path) {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(wrong(&error)),
            Ok(mut file) => {
                file.write_all(content.as_str().unwrap_or_default().as_bytes()).map_err(|error| wrong(&error))?;
                let _ = app.opener().reveal_item_in_dir(&path);
                return Ok(json!(path));
            }
        }
    }
    Err(wrong(&"There are too many of these files already."))
}
