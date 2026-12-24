// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! The logbook, undo, saved routes, and the difference between two texts.

use super::sync::Compared;
use super::{App, clean};
use crate::core::engine::{hash, read_all};
use crate::core::receipt;
use crate::core::logbook::{Change, Delivery, Route, Standing, Trip, UndoRow, Voyage};
use crate::core::remote::{Remote, path};
use crate::core::sites::{Connector, LOCAL};
use crate::core::sync::SyncOptions;
use crate::error::{AppError, ErrorKind, Result};
use crate::state::{Settings, lock};
use futures::StreamExt;
use serde::Serialize;
use similar::{ChangeTag, TextDiff};
use std::sync::Arc;
use tauri::WebviewWindow;

#[tauri::command]
pub async fn trips(state: App<'_>, offset: u32, limit: u32) -> Result<Vec<Trip>> {
    state.logbook.trips(offset, limit)
}

#[tauri::command]
pub async fn trip_changes(state: App<'_>, trip: String) -> Result<Vec<Change>> {
    state.logbook.changes(&trip)
}

#[tauri::command]
pub async fn kept_size(state: App<'_>) -> Result<u64> {
    state.logbook.size()
}

/// Looks at the server; changes nothing.
#[tauri::command]
pub async fn undo_check(state: App<'_>, trip: String, op: String) -> Result<Vec<UndoRow>> {
    let op = state.op(&op);
    let site = state.logbook.site_of(&trip)?;
    let remote = state.hub.get(site).await?;
    let rows = match state.logbook.check(&trip, &*remote, &op.stop).await {
        Err(e) if e.is_connection() && site != LOCAL => {
            state.hub.drop_site(site);
            state.logbook.check(&trip, &*state.hub.get(site).await?, &op.stop).await?
        }
        r => r?,
    };
    *lock(&state.undo) = Some((trip, rows.clone()));
    Ok(rows)
}

/// `picked` are changes from the last `undo_check` of this trip.
#[tauri::command]
pub async fn undo_apply(state: App<'_>, trip: String, picked: Vec<i64>) -> Result<String> {
    let rows = {
        let u = lock(&state.undo);
        let found = u.as_ref().filter(|(t, _)| *t == trip).map(|(_, r)| r.clone());
        found.ok_or_else(|| AppError::new(ErrorKind::NotFound, "This view is out of date.").hint("Open the entry again."))?
    };
    if rows.iter().any(|r| picked.contains(&r.change.id) && r.standing == Standing::NotKept) {
        return Err(AppError::invalid("There is no old version of one of these files."));
    }
    let items = state.logbook.undo(&rows, &picked)?;
    if items.is_empty() {
        return Err(AppError::invalid("Nothing is selected."));
    }
    let site = state.logbook.site_of(&trip)?;
    // Going back is as careful as going live.
    let delivery = if site == LOCAL {
        None
    } else {
        Some(Delivery { stages: state.hub.get(site).await?.caps().temp_rename, note: None, web: state.logbook.trip(&trip)?.web })
    };
    let voyage = Voyage { undoes: Some(trip.clone()), delivery, ..Voyage::new("undo") };
    let batch = state.queue.add_as(LOCAL, site, &items, &voyage)?;
    *lock(&state.undo) = None;
    Ok(batch)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Seen {
    path: String,
    /// `same`, `changed`, `missing`, or `later` when Ferrybox changed it again itself
    state: &'static str,
}

/// Read every delivered file from the server again and compare it with what was
/// delivered. Changes nothing.
#[tauri::command]
pub async fn trip_verify(state: App<'_>, trip: String, op: String, progress: tauri::ipc::Channel<usize>) -> Result<Vec<Seen>> {
    let op = state.op(&op);
    let remote = state.hub.get(state.logbook.site_of(&trip)?).await?;
    let later = state.logbook.changed_later(&trip)?;
    let files: Vec<Change> = state.logbook.changes(&trip)?.into_iter().filter(|c| c.sha.is_some()).collect();
    let (stop, r, later) = (&op.stop, &*remote, &later);
    let looks = files.into_iter().map(|c| async move {
        let state = if later.contains(&c.path) {
            "later"
        } else if r.stat(&c.path).await?.is_none() {
            "missing"
        } else if c.sha.as_deref() == Some(hash(r, &c.path, stop).await?.as_str()) {
            "same"
        } else {
            "changed"
        };
        Ok::<_, AppError>(Seen { path: c.path, state })
    });
    let mut looks = futures::stream::iter(looks).buffered(remote.caps().max_parallel.clamp(1, 4));
    let mut out = vec![];
    while let Some(s) = looks.next().await {
        out.push(s?);
        let _ = progress.send(out.len());
    }
    Ok(out)
}

/// Save the record of a delivery as a page for the client.
#[tauri::command]
pub async fn trip_receipt(window: WebviewWindow, state: App<'_>, trip: String) -> Result<Option<String>> {
    let t = state.logbook.trip(&trip)?;
    if t.stage.as_deref() != Some("done") {
        return Err(AppError::invalid("This delivery is not finished yet."));
    }
    let site = state.hub.sites()?.into_iter().find(|s| s.id == t.site).map(|s| s.name).unwrap_or_default();
    let html = receipt::write(&t, &state.logbook.changes(&trip)?, &site, &Settings::load(&state.db)?.business);
    let day = chrono::Local::now().format("%Y-%m-%d");
    let name = path::safe_local_name(&format!("Delivery {} {day}.html", t.route.as_deref().unwrap_or(&site)));
    let Some(target) = super::app::save_as(window, "Save the receipt", &name, ("Web page", "html")).await? else { return Ok(None) };
    std::fs::write(&target, html)?;
    Ok(Some(target.to_string_lossy().into_owned()))
}

// ---- routes

#[tauri::command]
pub async fn routes(state: App<'_>) -> Result<Vec<Route>> {
    state.routes.all()
}

/// Save the comparison on screen as a route. The equal files it found are what
/// the route remembers first.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn route_add(state: App<'_>, name: String, left_site: i64, left: String, right_site: i64, right: String, options: SyncOptions, plan: Option<String>) -> Result<Route> {
    let r = Route { id: 0, name, left_site, left: clean(left_site, &left)?, right_site, right: clean(right_site, &right)?, options, web: None, last_run: None };
    let id = state.routes.save(&r)?;
    if let Some(p) = plan.and_then(|p| lock(&state.plans).get_mut(&p).map(|p| {
        p.route = Some(id);
        p.equal.clone()
    })) {
        state.routes.seen_equal(id, &p)?;
    }
    state.routes.get(id)
}

/// Rename a route or change its rules. Free for every route there is.
#[tauri::command]
pub async fn route_change(state: App<'_>, id: i64, name: String, options: SyncOptions) -> Result<Route> {
    let r = Route { name, options, ..state.routes.get(id)? };
    state.routes.save(&r)?;
    state.routes.get(id)
}

#[tauri::command]
pub async fn route_delete(state: App<'_>, id: i64) -> Result<()> {
    state.routes.delete(id)
}

// ---- differences

const TEXT_LIMIT: u64 = 1024 * 1024;

#[derive(Serialize)]
pub struct Line {
    /// `same`, `old` or `new`; `gap` stands for lines left out.
    kind: &'static str,
    old: Option<usize>,
    new: Option<usize>,
    text: String,
}

#[derive(Serialize)]
pub struct Difference {
    /// `lines`, `equal`, `binary` or `tooLarge`
    kind: &'static str,
    lines: Vec<Line>,
    removed: usize,
    added: usize,
}

async fn text_of(remote: Arc<dyn Remote>, p: &str) -> Result<Text> {
    let e = remote.stat(p).await?.ok_or_else(|| AppError::not_found(p))?;
    let size = e.size.unwrap_or(0);
    if size > TEXT_LIMIT {
        return Ok(Err("tooLarge"));
    }
    let b = read_all(&*remote, p, 0, size).await?;
    Ok(if b.contains(&0) { Err("binary") } else { Ok(b) })
}

pub fn differ(a: &[u8], b: &[u8]) -> Difference {
    let none = |kind| Difference { kind, lines: vec![], removed: 0, added: 0 };
    if a == b {
        return none("equal");
    }
    let (a, b) = (String::from_utf8_lossy(a), String::from_utf8_lossy(b));
    // Line ends often differ between Windows and a server; say so instead of
    // showing every line twice.
    let plain = |s: &str| s.replace("\r\n", "\n");
    let (x, y) = (plain(&a), plain(&b));
    if x == y {
        return none("lineEnds");
    }
    let d = TextDiff::configure().timeout(std::time::Duration::from_secs(2)).diff_lines(&x, &y);
    let mut out = none("lines");
    let mut last = 0;
    for (i, group) in d.grouped_ops(3).iter().enumerate() {
        let first = group.first().map_or(0, |o| o.old_range().start);
        if i > 0 || first > 0 {
            out.lines.push(Line { kind: "gap", old: None, new: None, text: first.saturating_sub(last).to_string() });
        }
        for op in group {
            for c in d.iter_changes(op) {
                let kind = match c.tag() {
                    ChangeTag::Equal => "same",
                    ChangeTag::Delete => {
                        out.removed += 1;
                        "old"
                    }
                    ChangeTag::Insert => {
                        out.added += 1;
                        "new"
                    }
                };
                out.lines.push(Line { kind, old: c.old_index().map(|n| n + 1), new: c.new_index().map(|n| n + 1), text: c.value().trim_end_matches('\n').into() });
            }
            last = op.old_range().end;
        }
    }
    out
}

/// What is different between two files, read as text.
#[tauri::command]
pub async fn difference(state: App<'_>, old_site: i64, old: String, new_site: i64, new: String) -> Result<Difference> {
    let (old, new) = (clean(old_site, &old)?, clean(new_site, &new)?);
    let (a, b) = tokio::try_join!(state.hub.get(old_site), state.hub.get(new_site))?;
    show(tokio::try_join!(text_of(a, &old), text_of(b, &new))?).await
}

/// The old version in the logbook against what is there now.
#[tauri::command]
pub async fn trip_difference(state: App<'_>, trip: String, change: i64) -> Result<Difference> {
    let (kept, path) = state.logbook.kept_file(&trip, change)?;
    let site = state.logbook.site_of(&trip)?;
    let (a, b) = tokio::try_join!(state.hub.get(LOCAL), state.hub.get(site))?;
    let now = async {
        // Deleted: everything is what would come back.
        if b.stat(&path).await?.is_none() { Ok(Ok(vec![])) } else { text_of(b.clone(), &path).await }
    };
    show(tokio::try_join!(text_of(a, &kept), now)?).await
}

/// The text of a file, or why there are no lines to show.
type Text = std::result::Result<Vec<u8>, &'static str>;

async fn show((a, b): (Text, Text)) -> Result<Difference> {
    match (a, b) {
        (Ok(a), Ok(b)) => tauri::async_runtime::spawn_blocking(move || differ(&a, &b)).await.map_err(|e| AppError::internal(e.to_string())),
        (Err(kind), _) | (_, Err(kind)) => Ok(Difference { kind, lines: vec![], removed: 0, added: 0 }),
    }
}

/// Start a saved route: compare its folders by its own rules and memory.
#[tauri::command]
pub async fn route_compare(state: App<'_>, id: i64, op: String, progress: tauri::ipc::Channel<usize>) -> Result<Compared> {
    let r = state.routes.get(id)?;
    super::sync::run(&state, (r.left_site, r.left), (r.right_site, r.right), r.options, Some(id), &op, progress).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences_are_short_and_ignore_line_ends() {
        let long: String = (0..100).map(|n| format!("line {n}\n")).collect();
        let d = differ(long.as_bytes(), long.replace("line 50\n", "changed\nadded\n").as_bytes());
        assert_eq!((d.kind, d.removed, d.added), ("lines", 1, 2));
        assert_eq!(d.lines.len(), 1 + 3 + 3 + 3);
        assert_eq!((d.lines[0].kind, d.lines[0].text.as_str()), ("gap", "47"));
        assert_eq!((d.lines[4].kind, d.lines[4].old, d.lines[4].text.as_str()), ("old", Some(51), "line 50"));
        assert_eq!(differ(b"a\r\nb\r\n", b"a\nb\n").kind, "lineEnds");
        assert_eq!(differ(b"a", b"a").kind, "equal");
        assert_eq!(differ(b"a\n", b"").removed, 1);
    }
}
