// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use super::{App, clean};
use crate::core::edit::{Answer, Edit};
use crate::core::engine::ConflictRule;
use crate::core::queue::{Item, JobRow};
use crate::core::remote::{Entry, EntryKind, path};
use crate::core::sites::{Connector, LOCAL};
use crate::error::{AppError, Result};
use crate::platform;
use crate::state::Settings;
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    path: String,
    kind: Option<EntryKind>,
    #[serde(default)]
    link_dir: bool,
    size: Option<u64>,
}

/// Queue files and folders for the other side.
#[tauri::command]
pub async fn transfer(state: App<'_>, from: i64, to: i64, sources: Vec<Source>, dir: String, rule: Option<ConflictRule>, storage_class: Option<String>) -> Result<String> {
    let dir = clean(to, &dir)?;
    if cfg!(windows) && to == LOCAL && dir == "/" {
        return Err(AppError::invalid("Choose a folder first.").hint("Open a drive or folder on this computer, then try again."));
    }
    let rule = match rule {
        Some(r) => r,
        None => Settings::load(&state.db)?.default_rule,
    };
    let mut items = vec![];
    for s in sources {
        let p = clean(from, &s.path)?;
        let e = match s.kind {
            Some(kind) => Entry { size: s.size, link_dir: s.link_dir, ..Entry::new(&p, kind) },
            // Dropped from Explorer: only the path is known.
            None => state.hub.get(from).await?.stat(&p).await?.ok_or_else(|| AppError::not_found(&p))?,
        };
        let name = if to == LOCAL { path::safe_local_name(&e.name) } else { e.name.clone() };
        let mut item = Item::copy(&e, path::join(&dir, &name), rule);
        item.storage_class = storage_class.clone().filter(|c| !c.is_empty());
        items.push(item);
    }
    if items.is_empty() {
        return Err(AppError::invalid("Nothing is selected."));
    }
    state.queue.add(from, to, &items)
}

#[tauri::command]
pub async fn queue_page(state: App<'_>, filter: String, offset: u32, limit: u32) -> Result<Vec<JobRow>> {
    state.queue.page(&filter, offset, limit)
}

/// `ids` empty means every job the action makes sense for.
#[tauri::command]
pub async fn queue_do(state: App<'_>, action: String, ids: Vec<i64>) -> Result<()> {
    let all = |states: &[&str]| -> Result<Vec<i64>> {
        if ids.is_empty() { state.queue.ids(&states.iter().map(|s| s.to_string()).collect::<Vec<_>>()) } else { Ok(ids.clone()) }
    };
    match action.as_str() {
        "pause" => state.queue.pause(&all(&["queued", "running"])?),
        "resume" => state.queue.resume(&all(&["paused"])?),
        "retry" => state.queue.resume(&all(&["failed"])?),
        "cancel" => state.queue.cancel(&all(&["queued", "running", "paused", "failed", "conflict", "ready"])?).await,
        "top" => state.queue.move_to_top(&ids),
        "clear" => state.queue.clear_finished(),
        "now" => state.queue.try_now(),
        "hold" => {
            state.queue.hold(true);
            Ok(())
        }
        "release" => {
            state.queue.hold(false);
            Ok(())
        }
        _ => Err(AppError::invalid("Unknown action.")),
    }
}

#[tauri::command]
pub async fn queue_decide(state: App<'_>, id: i64, rule: ConflictRule, all: bool) -> Result<()> {
    if rule == ConflictRule::Ask {
        return Err(AppError::invalid("Choose what should happen to the file."));
    }
    state.queue.decide(id, rule, all)
}

#[tauri::command]
pub async fn edit_open(state: App<'_>, site: i64, path: String) -> Result<Edit> {
    if site == LOCAL {
        return Err(AppError::invalid("This file is already on this computer."));
    }
    let e = state.editor.open(site, &clean(site, &path)?).await?;
    platform::edit_file(&e.local, &Settings::load(&state.db)?.editor)?;
    Ok(e)
}

/// Open a file on this PC, by the same rules as a downloaded one.
#[tauri::command]
pub async fn open_local(state: App<'_>, path: String) -> Result<()> {
    platform::edit_file(&clean(LOCAL, &path)?, &Settings::load(&state.db)?.editor)
}

#[tauri::command]
pub async fn edit_do(state: App<'_>, id: String, action: String) -> Result<()> {
    match action.as_str() {
        "show" => platform::edit_file(&state.editor.local(&id)?, &Settings::load(&state.db)?.editor),
        "upload" => state.editor.upload(&id, ConflictRule::Ask).await,
        "overwrite" => state.editor.answer(&id, Answer::Overwrite).await,
        "reload" => state.editor.answer(&id, Answer::Reload).await,
        "saveCopy" => state.editor.answer(&id, Answer::SaveCopy).await,
        "close" => state.editor.close(&id, false),
        "discard" => state.editor.close(&id, true),
        _ => Err(AppError::invalid("Unknown action.")),
    }
}
