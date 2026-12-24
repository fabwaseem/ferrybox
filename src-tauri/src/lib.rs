// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
pub mod commands;
pub mod core;
pub mod db;
pub mod error;
pub mod platform;
pub mod state;

use crate::core::edit::Editor;
use crate::core::logbook::{Logbook, Routes};
use crate::core::queue::Queue;
use crate::core::remote::local::from_native;
use crate::core::sites::{Hub, Vault};
use crate::error::Result;
use crate::state::{AppState, Settings};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use tauri::{AppHandle, Emitter, Manager, WindowEvent};
use tauri_plugin_window_state::StateFlags;

fn build_state(app: &AppHandle) -> Result<AppState> {
    // A separate folder keeps tests, and portable copies, away from real data.
    let custom = std::env::var_os("FERRYBOX_DATA_DIR").map(PathBuf::from);
    let data_dir = match &custom {
        Some(d) => d.clone(),
        None => app.path().app_data_dir().map_err(|e| error::AppError::internal(e.to_string()))?,
    };
    std::fs::create_dir_all(&data_dir)?;
    if let Ok(log) = std::fs::File::create(data_dir.join("ferrybox.log")) {
        let filter = tracing_subscriber::EnvFilter::new("warn,ferrybox_lib=info");
        let _ = tracing_subscriber::fmt().with_ansi(false).with_env_filter(filter).with_writer(std::sync::Mutex::new(log)).try_init();
    }
    let db = db::Db::open(&data_dir.join("ferrybox.db"))?;
    let service = match &custom {
        Some(d) => format!("Ferrybox ({})", d.display()),
        None => "Ferrybox".into(),
    };
    let hub = Hub::new(db.clone(), Arc::new(Vault { service }))
        .with_sample(from_native(&data_dir.join("practice-site"))?);
    let hub = Arc::new(hub);
    let settings = Settings::load(&db)?;
    let queue = Queue::new(db.clone(), hub.clone(), false)?;
    // Work left from last time waits for the user unless they said otherwise.
    let c = queue.counts()?;
    if c.queued > 0 && !settings.auto_resume {
        queue.hold(true);
    }
    let logbook = Logbook::new(db.clone(), data_dir.join("old versions"), settings.rules())?;
    queue.log_to(logbook.clone());
    settings.apply(&queue);
    let editor = Editor::new(data_dir.join("editing"), db.clone(), hub.clone(), queue.clone())?;
    editor.log_to(logbook.clone());
    Ok(AppState {
        routes: Routes(db.clone()),
        db,
        hub,
        queue,
        editor,
        logbook,
        data_dir,
        ops: Default::default(),
        plans: Default::default(),
        undo: Default::default(),
        previews: Default::default(),
        imports: Default::default(),
        stream: Default::default(),
        asked_to_close: Default::default(),
    })
}

fn focus(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
    }
}

/// The menu bar of macOS. Without it Cmd+C and Cmd+V would not work, and with
/// the standard one Cmd+W would close the window instead of a tab.
#[cfg(target_os = "macos")]
fn menu(app: &AppHandle) -> tauri::Result<()> {
    use tauri::menu::{MenuBuilder, MenuItemBuilder, SubmenuBuilder};
    let quit = MenuItemBuilder::with_id("quit", "Quit Ferrybox").accelerator("Cmd+Q").build(app)?;
    let own = SubmenuBuilder::new(app, "Ferrybox").services().separator().hide().hide_others().show_all().separator().item(&quit).build()?;
    let edit = SubmenuBuilder::new(app, "Edit").undo().redo().separator().cut().copy().paste().select_all().build()?;
    let window = SubmenuBuilder::new(app, "Window").minimize().maximize().fullscreen().build()?;
    app.set_menu(MenuBuilder::new(app).items(&[&own, &edit, &window]).build()?)?;
    // Goes the same way as the close button, so running transfers are asked about.
    app.on_menu_event(|app, e| {
        if e.id() == "quit"
            && let Some(w) = app.get_webview_window("main")
        {
            let _ = w.close();
        }
    });
    Ok(())
}

pub fn run() {
    let mut builder = tauri::Builder::default();
    // A test copy must not hand over to the user's running Ferrybox.
    if std::env::var_os("FERRYBOX_DATA_DIR").is_none() {
        builder = builder.plugin(tauri_plugin_single_instance::init(|app, _, _| focus(app)));
    }
    let result = builder
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_window_state::Builder::default().with_state_flags(StateFlags::all() & !StateFlags::VISIBLE & !StateFlags::DECORATIONS).build())
        .register_asynchronous_uri_scheme_protocol("ferry", |ctx, request, responder| {
            commands::preview::serve(ctx.app_handle().clone(), request, responder);
        })
        .setup(|app| {
            let handle = app.handle().clone();
            if commands::app::updates_configured(&handle) {
                handle.plugin(tauri_plugin_updater::Builder::new().build())?;
            }
            let state = match build_state(&handle) {
                Ok(s) => s,
                Err(e) => {
                    use tauri_plugin_dialog::DialogExt;
                    handle
                        .dialog()
                        .message(format!("{}\n\n{}", e.message, e.hint.unwrap_or_default()))
                        .title("Ferrybox cannot start")
                        .blocking_show();
                    std::process::exit(1);
                }
            };
            let (queue, editor, logbook) = (state.queue.clone(), state.editor.clone(), state.logbook.clone());
            app.manage(state);
            tauri::async_runtime::spawn(async move {
                loop {
                    let l = logbook.clone();
                    let done = tauri::async_runtime::spawn_blocking(move || l.tidy(db::now_ms())).await;
                    if let Ok(Err(e)) = done {
                        tracing::warn!(error = %e, "logbook was not tidied");
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
                }
            });
            tauri::async_runtime::spawn(async move {
                if let Err(e) = editor.watch() {
                    tracing::error!(error = %e, "edited files are not watched");
                }
                queue.run().await;
            });
            #[cfg(windows)]
            if let Some(w) = app.get_webview_window("main") {
                platform::install_snap(&w)?;
            }
            #[cfg(target_os = "macos")]
            menu(&handle)?;
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let app = window.app_handle().clone();
                let state = app.state::<AppState>();
                let busy = !state.queue.is_held() && state.queue.counts().is_ok_and(|c| c.running + c.queued > 0);
                // A second try closes anyway, in case the window no longer answers.
                if busy && !state.asked_to_close.swap(true, Ordering::AcqRel) {
                    let _ = window.emit("close-asked", ());
                    return;
                }
                let app = app.clone();
                tauri::async_runtime::spawn(commands::app::quit_now(app));
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::app::start,
            commands::app::ready,
            commands::app::save_settings,
            commands::app::save_view,
            commands::app::subscribe,
            commands::app::cancel_op,
            commands::app::snap_rect,
            commands::app::answer_close,
            commands::app::open_link,
            commands::app::open_notices,
            commands::app::open_data_folder,
            commands::app::pick_path,
            commands::app::export_data,
            commands::app::update_check,
            commands::sites::list_sites,
            commands::sites::save_site,
            commands::sites::delete_site,
            commands::sites::add_sample,
            commands::sites::connect,
            commands::sites::disconnect,
            commands::sites::unlock_site,
            commands::sites::trust_server,
            commands::sites::list_trusted,
            commands::sites::forget_trusted,
            commands::sites::import_read,
            commands::sites::import_apply,
            commands::sites::key_file_exists,
            commands::files::list_dir,
            commands::files::make_dir,
            commands::files::make_file,
            commands::files::rename,
            commands::files::delete,
            commands::files::folder_size,
            commands::files::set_mode,
            commands::files::reveal,
            commands::files::object_info,
            commands::files::object_update,
            commands::files::presign,
            commands::transfer::transfer,
            commands::transfer::queue_page,
            commands::transfer::queue_do,
            commands::transfer::queue_decide,
            commands::transfer::edit_open,
            commands::transfer::open_local,
            commands::transfer::edit_do,
            #[cfg(windows)]
            commands::drag::drag_out,
            commands::sync::sync_compare,
            commands::sync::sync_check,
            commands::sync::sync_apply,
            commands::logbook::trips,
            commands::logbook::trip_changes,
            commands::logbook::trip_difference,
            commands::logbook::kept_size,
            commands::logbook::trip_verify,
            commands::logbook::trip_receipt,
            commands::logbook::undo_check,
            commands::logbook::undo_apply,
            commands::logbook::routes,
            commands::logbook::route_add,
            commands::logbook::route_change,
            commands::logbook::route_delete,
            commands::logbook::route_compare,
            commands::logbook::difference,
            commands::preview::preview_open,
            commands::preview::preview_close,
        ])
        .run(tauri::generate_context!());
    if let Err(e) = result {
        tracing::error!(error = %e, "Ferrybox could not start");
        std::process::exit(1);
    }
}
