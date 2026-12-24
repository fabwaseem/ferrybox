// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use super::App;
use crate::core::import::{Found, filezilla, sshconfig, winscp};
use crate::core::remote::Caps;
use crate::core::remote::local::{from_native, native};
use crate::core::sites::{Connector, LOCAL, Site, SiteConfig, TrustedKey};
use crate::error::{AppError, ErrorKind, Result};
use crate::state::lock;
use serde::Serialize;
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
pub async fn list_sites(state: App<'_>) -> Result<Vec<Site>> {
    state.hub.sites()
}

#[tauri::command]
pub async fn save_site(state: App<'_>, id: Option<i64>, name: String, mut config: SiteConfig, secret: Option<String>) -> Result<Site> {
    // Only `add_sample` makes practice sites; the mark lifts the plan limit.
    config.sample = match id {
        Some(id) => state.hub.site(id)?.config.sample,
        None => false,
    };
    let site = state.hub.save(id, &name, config, secret)?;
    state.queue.unblock(site.id);
    Ok(site)
}

#[tauri::command]
pub async fn delete_site(state: App<'_>, id: i64) -> Result<()> {
    let open: Vec<i64> = {
        let mut out = vec![];
        for filter in ["active", "problems"] {
            let mut at = 0;
            loop {
                let page = state.queue.page(filter, at, 1000)?;
                at += page.len() as u32;
                let end = page.len() < 1000;
                out.extend(page.into_iter().filter(|j| j.src_site == id || j.dst_site == id).map(|j| j.id));
                if end {
                    break;
                }
            }
        }
        out
    };
    state.queue.cancel(&open).await?;
    state.hub.delete(id)
}

#[tauri::command]
pub async fn add_sample(state: App<'_>) -> Result<Site> {
    if let Some(s) = state.hub.sites()?.into_iter().find(|s| s.config.sample) {
        return Ok(s);
    }
    let dir = from_native(&state.data_dir.join("practice-site"))?;
    let made = tauri::async_runtime::spawn_blocking(move || crate::core::remote::sample::create(&dir)).await;
    made.map_err(|e| AppError::internal(e.to_string()))??;
    let config = SiteConfig { host: "practice.local".into(), user: "practice".into(), sample: true, ..Default::default() };
    state.hub.save(None, "Practice site", config, None)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Connected {
    caps: Caps,
    home: String,
}

#[tauri::command]
pub async fn connect(state: App<'_>, site: i64) -> Result<Connected> {
    let remote = state.hub.get(site).await?;
    state.queue.unblock(site);
    let start = if site == LOCAL { String::new() } else { state.hub.site(site)?.config.remote_dir };
    let home = if start.is_empty() { remote.home().await? } else { start };
    Ok(Connected { caps: remote.caps(), home })
}

#[tauri::command]
pub async fn disconnect(state: App<'_>, site: i64) -> Result<()> {
    state.hub.drop_site(site);
    Ok(())
}

#[tauri::command]
pub async fn unlock_site(state: App<'_>, site: i64, secret: String, remember: bool) -> Result<()> {
    state.hub.unlock(site, secret, remember)?;
    state.queue.unblock(site);
    Ok(())
}

#[tauri::command]
pub async fn trust_server(state: App<'_>, site: i64, fingerprint: String) -> Result<()> {
    let c = state.hub.site(site)?.config;
    state.hub.trust.accept(&c.host, c.port, &fingerprint)?;
    state.hub.drop_site(site);
    state.queue.unblock(site);
    Ok(())
}

#[tauri::command]
pub async fn list_trusted(state: App<'_>) -> Result<Vec<TrustedKey>> {
    state.hub.trust.list()
}

#[tauri::command]
pub async fn forget_trusted(state: App<'_>, host: String, port: u16) -> Result<()> {
    state.hub.trust.forget(&host, port)?;
    for s in state.hub.sites()?.iter().filter(|s| s.config.host.eq_ignore_ascii_case(&host) && s.config.port == port) {
        state.hub.drop_site(s.id);
    }
    Ok(())
}

/// Look into another program's saved sites. Runs only after the user picks one.
#[tauri::command]
pub async fn import_read(app: AppHandle, window: WebviewWindow, state: App<'_>, source: String, choose: bool) -> Result<Option<Vec<Found>>> {
    let home = app.path().home_dir().map_err(|e| AppError::internal(e.to_string()))?;
    let usual = match source.as_str() {
        "filezilla" if !cfg!(windows) => home.join(".config").join("filezilla").join("sitemanager.xml"),
        "filezilla" => app.path().config_dir().map_err(|e| AppError::internal(e.to_string()))?.join("FileZilla").join("sitemanager.xml"),
        "ssh" => home.join(".ssh").join("config"),
        "winscp" if !choose => {
            let found = winscp::from_registry()?;
            *lock(&state.imports) = found.clone();
            return Ok(Some(found));
        }
        "winscp" => home.clone(),
        _ => return Err(AppError::invalid("Unknown source.")),
    };
    #[cfg(debug_assertions)]
    let usual = std::env::var_os("FERRYBOX_TEST_IMPORT").map_or(usual, |d| std::path::Path::new(&d).join(&source));
    #[cfg(debug_assertions)]
    let choose = choose && std::env::var_os("FERRYBOX_TEST_IMPORT").is_none();
    let file = if choose {
        let d = window.dialog().file().set_parent(&window).set_title("Choose the file with saved sites");
        let picked = tauri::async_runtime::spawn_blocking(move || d.blocking_pick_file()).await;
        match picked.map_err(|e| AppError::internal(e.to_string()))?.and_then(|p| p.into_path().ok()) {
            Some(p) => p,
            None => return Ok(None),
        }
    } else {
        usual
    };
    let raw = std::fs::read(&file).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound => AppError::new(ErrorKind::NotFound, format!("There is no file at {}.", file.display()))
            .hint("Choose the file yourself if it is somewhere else."),
        _ => e.into(),
    })?;
    let text = String::from_utf8_lossy(&raw);
    let text = text.trim_start_matches('\u{feff}');
    let found = match source.as_str() {
        "filezilla" => filezilla::parse(text)?,
        "winscp" => winscp::parse(text)?,
        _ => sshconfig::parse(text, &from_native(&home)?, &std::env::var(if cfg!(windows) { "USERNAME" } else { "USER" }).unwrap_or_default()),
    };
    *lock(&state.imports) = found.clone();
    Ok(Some(found))
}

#[derive(Serialize)]
pub struct Imported {
    added: usize,
    problems: Vec<String>,
}

#[tauri::command]
pub async fn import_apply(state: App<'_>, picks: Vec<usize>, passwords: bool) -> Result<Imported> {
    let found = std::mem::take(&mut *lock(&state.imports));
    let mut out = Imported { added: 0, problems: vec![] };
    for i in picks {
        let Some(f) = found.get(i) else { continue };
        let secret = f.password.clone().filter(|_| passwords);
        match state.hub.save(None, &f.name, f.config.clone(), secret) {
            Ok(_) => out.added += 1,
            Err(e) => out.problems.push(format!("{}: {}", f.name, e.message)),
        }
    }
    Ok(out)
}

/// Check that a key file exists before saving, so the mistake shows up early.
#[tauri::command]
pub async fn key_file_exists(path: String) -> Result<bool> {
    let p = crate::core::remote::path::normalize(&path, true)?;
    Ok(native(&p).is_file())
}
