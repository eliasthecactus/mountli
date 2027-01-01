//! What only computers have: an icon in the menu bar, and folders that stay when the window is closed.

use std::error::Error;

use serde_json::{Value, json};
use tauri::{
    App, AppHandle, Builder, Manager, WindowEvent, Wry,
    image::Image,
    menu::{Menu, MenuItem, PredefinedMenuItem},
    tray::TrayIconBuilder,
};
use tauri_plugin_autostart::ManagerExt;

/// The system starts Mountli with this, and then no window appears.
const QUIET: &str = "--quiet";

pub fn plugins(app: Builder<Wry>) -> Builder<Wry> {
    let flags = tauri_plugin_window_state::StateFlags::all() - tauri_plugin_window_state::StateFlags::VISIBLE;
    // A second start shows the window that is already open.
    app.plugin(tauri_plugin_single_instance::init(|app, _, _| show(app)))
        .plugin(tauri_plugin_window_state::Builder::default().with_state_flags(flags).build())
        .plugin(tauri_plugin_autostart::Builder::new().arg(QUIET).build())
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

pub fn tray(app: &App) -> Result<(), Box<dyn Error>> {
    let menu = Menu::with_items(
        app,
        &[
            &MenuItem::with_id(app, "show", "Open Mountli", true, None::<&str>)?,
            &PredefinedMenuItem::separator(app)?,
            &MenuItem::with_id(app, "quit", "Quit Mountli", true, None::<&str>)?,
        ],
    )?;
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
