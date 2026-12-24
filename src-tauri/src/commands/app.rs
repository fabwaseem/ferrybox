// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use super::App;
use crate::core::edit::Edit;
use crate::core::queue::Tick;
use crate::core::remote::local::from_native;
use crate::error::{AppError, Result};
use crate::platform;
use crate::state::{Settings, lock};
use serde::Serialize;
use std::sync::atomic::Ordering;
use tauri::ipc::Channel;
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::DialogExt;
use tokio_util::sync::CancellationToken;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Start {
    settings: Settings,
    view: serde_json::Value,
    version: String,
    data_dir: String,
    home: String,
    snap_layouts: bool,
    updates: bool,
}

#[tauri::command]
pub async fn start(app: AppHandle, state: App<'_>) -> Result<Start> {
    let home = app.path().home_dir().ok().and_then(|p| from_native(&p).ok()).unwrap_or_else(|| "/".into());
    // Tests start in their own folder, not in that of the person at this PC.
    #[cfg(debug_assertions)]
    let home = std::env::var("FERRYBOX_TEST_HOME").unwrap_or(home);
    Ok(Start {
        settings: Settings::load(&state.db)?,
        view: state.db.get_setting("view")?.unwrap_or_default(),
        version: app.package_info().version.to_string(),
        data_dir: state.data_dir.to_string_lossy().into_owned(),
        home,
        #[cfg(windows)]
        snap_layouts: platform::is_windows_11(),
        #[cfg(not(windows))]
        snap_layouts: false,
        updates: updates_configured(&app),
    })
}

/// The first paint is done, so the window can appear without a white flash.
#[tauri::command]
pub async fn ready(window: WebviewWindow) -> Result<()> {
    let _ = window.show();
    let _ = window.set_focus();
    Ok(())
}

#[tauri::command]
pub async fn save_settings(state: App<'_>, settings: Settings) -> Result<Settings> {
    let s = settings.tidy();
    state.db.set_setting("settings", &s)?;
    state.tune(&s);
    Ok(s)
}

/// Open tabs, pane sizes and columns. Opaque here, so only the size is checked.
#[tauri::command]
pub async fn save_view(state: App<'_>, view: serde_json::Value) -> Result<()> {
    if view.to_string().len() > 256 * 1024 {
        return Err(AppError::internal("The layout is too large to save."));
    }
    state.db.set_setting("view", &view)
}

#[derive(Clone, Serialize)]
#[serde(tag = "type", content = "data", rename_all = "camelCase")]
pub enum Event {
    Tick(Box<Tick>),
    Edits(Vec<Edit>),
}

#[tauri::command]
pub async fn subscribe(state: App<'_>, events: Channel<Event>) -> Result<()> {
    let stop = CancellationToken::new();
    std::mem::replace(&mut *lock(&state.stream), stop.clone()).cancel();
    let (mut ticks, mut edits) = (state.queue.subscribe(), state.editor.subscribe());
    let _ = events.send(Event::Edits(state.editor.list()));
    let _ = events.send(Event::Tick(Box::new(state.queue.tick()?)));
    tauri::async_runtime::spawn(async move {
        use tokio::sync::broadcast::error::RecvError;
        loop {
            let next = tokio::select! {
                () = stop.cancelled() => return,
                t = ticks.recv() => match t { Ok(t) => Event::Tick(Box::new(t)), Err(RecvError::Lagged(_)) => continue, Err(_) => return },
                e = edits.recv() => match e { Ok(e) => Event::Edits(e), Err(RecvError::Lagged(_)) => continue, Err(_) => return },
            };
            if events.send(next).is_err() {
                return;
            }
        }
    });
    Ok(())
}

#[tauri::command]
pub async fn cancel_op(state: App<'_>, op: String) -> Result<()> {
    if let Some(t) = lock(&state.ops).get(&op) {
        t.cancel();
    }
    Ok(())
}

#[tauri::command]
pub async fn snap_rect(x: i32, y: i32, width: i32, height: i32, window: WebviewWindow) -> Result<()> {
    #[cfg(windows)]
    let _ = window.run_on_main_thread(move || platform::set_snap_rect(x, y, width.max(0), height.max(0)));
    #[cfg(not(windows))]
    let _ = (x, y, width, height, window);
    Ok(())
}

pub async fn quit_now(app: AppHandle) {
    let state = app.state::<crate::state::AppState>();
    state.queue.close(std::time::Duration::from_secs(8)).await;
    app.exit(0);
}

/// The answer to "transfers are still running".
#[tauri::command]
pub async fn answer_close(app: AppHandle, state: App<'_>, close: bool) -> Result<()> {
    state.asked_to_close.store(false, Ordering::Release);
    if close {
        quit_now(app.clone()).await;
    }
    Ok(())
}

/// The few addresses the About page leads to.
#[tauri::command]
pub async fn open_link(to: String) -> Result<()> {
    platform::open_url(match to.as_str() {
        "maker" => "https://fabwaseem.com/",
        "source" => "https://github.com/fabwaseem/ferrybox",
        _ => return Err(AppError::invalid("Ferrybox does not know this address.")),
    })
}

/// The licence of Ferrybox, or those of the software and fonts inside it.
#[tauri::command]
pub async fn open_notices(app: AppHandle, own: bool) -> Result<()> {
    let folder = app.path().resource_dir().map_err(|_| AppError::invalid("The licences were not found.").hint("Install Ferrybox again."))?;
    let file = if own { "LICENSE.txt" } else { "THIRD-PARTY-NOTICES.txt" };
    platform::edit_file(&from_native(&folder.join(file))?, "")
}

#[tauri::command]
pub async fn open_data_folder(state: App<'_>) -> Result<()> {
    platform::reveal(&from_native(&state.data_dir.join("ferrybox.db"))?)
}

/// `kind` picks the title and filter, so the window cannot open other dialogs.
#[tauri::command]
pub async fn pick_path(window: WebviewWindow, kind: String) -> Result<Option<String>> {
    #[cfg(debug_assertions)]
    if let Ok(p) = std::env::var("FERRYBOX_TEST_PICK") {
        return Ok(Some(p));
    }
    let d = window.dialog().file().set_parent(&window);
    let picked = tauri::async_runtime::spawn_blocking(move || match kind.as_str() {
        "folder" => d.set_title("Choose a folder").blocking_pick_folder(),
        "key" => d.set_title("Choose a private key").blocking_pick_file(),
        "editor" if cfg!(windows) => d.set_title("Choose an editor").add_filter("Programs", &["exe"]).blocking_pick_file(),
        "editor" => d.set_title("Choose an editor").blocking_pick_file(),
        _ => None,
    })
    .await
    .map_err(|e| AppError::internal(e.to_string()))?;
    picked.and_then(|p| p.into_path().ok()).map(|p| from_native(&p)).transpose()
}

pub async fn save_as(window: WebviewWindow, title: &str, name: &str, kind: (&str, &str)) -> Result<Option<std::path::PathBuf>> {
    match std::env::var("FERRYBOX_TEST_PICK") {
        Ok(p) if cfg!(debug_assertions) => Ok(Some(std::path::PathBuf::from(p))),
        _ => {
            let d = window.dialog().file().set_parent(&window).set_title(title).set_file_name(name).add_filter(kind.0, &[kind.1]);
            let picked = tauri::async_runtime::spawn_blocking(move || d.blocking_save_file()).await;
            Ok(picked.map_err(|e| AppError::internal(e.to_string()))?.and_then(|p| p.into_path().ok()))
        }
    }
}

/// Everything Ferrybox keeps, as one readable file. Passwords stay out of it.
#[tauri::command]
pub async fn export_data(window: WebviewWindow, state: App<'_>) -> Result<Option<String>> {
    let Some(target) = save_as(window, "Export Ferrybox data", "ferrybox-export.json", ("JSON", "json")).await? else { return Ok(None) };
    let mut transfers = vec![];
    loop {
        let page = state.queue.page("all", transfers.len() as u32, 1000)?;
        let last = page.len() < 1000;
        transfers.extend(page);
        if last {
            break;
        }
    }
    let mut trips = vec![];
    loop {
        let page = state.logbook.trips(trips.len() as u32, 500)?;
        let last = page.len() < 500;
        for t in page {
            let changes = state.logbook.changes(&t.id)?;
            trips.push(serde_json::json!({ "entry": t, "changes": changes }));
        }
        if last {
            break;
        }
    }
    let all = serde_json::json!({
        "program": "Ferrybox",
        "version": env!("CARGO_PKG_VERSION"),
        "exported": chrono::Utc::now().to_rfc3339(),
        "note": format!("Passwords and secret keys are not included. {} keeps them.", platform::VAULT),
        "settings": Settings::load(&state.db)?,
        "sites": state.hub.sites()?,
        "trustedServers": state.hub.trust.list()?,
        "routes": state.routes.all()?,
        "logbook": trips,
        "transfers": transfers,
    });
    std::fs::write(&target, serde_json::to_vec_pretty(&all)?)?;
    Ok(Some(target.to_string_lossy().into_owned()))
}

/// Updates need an address and a public key in `tauri.conf.json`. Without them
/// the plugin is never loaded and nothing goes over the network.
pub fn updates_configured(app: &AppHandle) -> bool {
    app.config().plugins.0.contains_key("updater")
}

#[tauri::command]
pub async fn update_check(app: AppHandle, install: bool) -> Result<Option<String>> {
    use tauri_plugin_updater::UpdaterExt;
    if !updates_configured(&app) {
        return Ok(None);
    }
    let fail = |e: tauri_plugin_updater::Error| AppError::network(format!("Could not check for updates: {e}"));
    let Some(update) = app.updater().map_err(fail)?.check().await.map_err(fail)? else { return Ok(None) };
    if install {
        update.download_and_install(|_, _| {}, || {}).await.map_err(fail)?;
    }
    Ok(Some(update.version))
}
