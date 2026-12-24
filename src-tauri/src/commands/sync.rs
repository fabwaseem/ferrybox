// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use super::{App, clean};
use crate::core::logbook::{Delivery, Leg, Route, Voyage};
use crate::core::engine::read_all;
use crate::core::preflight::{self, Finding, PAGE_LIMIT};
use crate::core::sitecheck;
use crate::core::sites::{Connector, LOCAL};
use crate::core::sync::{Action, Plan, Side, SyncOptions, compare_since, orders};
use crate::error::{AppError, ErrorKind, Result};
use crate::state::{AppState, SavedPlan, lock};
use serde::{Deserialize, Serialize};
use tauri::ipc::Channel;

#[derive(Serialize)]
pub struct Compared {
    id: String,
    #[serde(flatten)]
    plan: Plan,
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn sync_compare(state: App<'_>, left_site: i64, left: String, right_site: i64, right: String, options: SyncOptions, op: String, progress: Channel<usize>) -> Result<Compared> {
    run(&state, (left_site, left), (right_site, right), options, None, &op, progress).await
}

pub async fn run(state: &AppState, left: (i64, String), right: (i64, String), options: SyncOptions, route: Option<i64>, op: &str, progress: Channel<usize>) -> Result<Compared> {
    let op = state.op(op);
    let (a, b) = (state.hub.get(left.0).await?, state.hub.get(right.0).await?);
    let l = Side { remote: &*a, site: left.0, root: clean(left.0, &left.1)? };
    let r = Side { remote: &*b, site: right.0, root: clean(right.0, &right.1)? };
    let base = route.map(|id| state.routes.baseline(id)).transpose()?.unwrap_or_default();
    let mut plan = compare_since(&l, &r, &options, &base, &op.stop, &|n| {
        let _ = progress.send(n);
    })
    .await?;
    // Somebody who stopped this one must not see it replace the next.
    if op.stop.is_cancelled() {
        return Err(AppError::cancelled());
    }
    let equal = std::mem::take(&mut plan.equal);
    if let Some(id) = route {
        state.routes.seen_equal(id, &equal)?;
    }
    let id = uuid::Uuid::new_v4().to_string();
    let saved = SavedPlan { left: (l.site, l.root), right: (r.site, r.root), rows: plan.rows.clone(), route, equal, names: std::mem::take(&mut plan.names), exclude: options.exclude.clone(), made: std::time::Instant::now() };
    let mut plans = lock(&state.plans);
    // One is on screen. A few more, because an abandoned one may finish later.
    while plans.len() > 2 {
        let Some(oldest) = plans.iter().min_by_key(|(_, p)| p.made).map(|(k, _)| k.clone()) else { break };
        plans.remove(&oldest);
    }
    plans.insert(id.clone(), saved);
    Ok(Compared { id, plan })
}

#[derive(Deserialize)]
pub struct Slip {
    note: String,
    /// A page of the site to look at before and after.
    web: String,
}

fn chosen(state: &AppState, id: &str, changes: Vec<(usize, Action)>) -> Result<SavedPlan> {
    let mut plan = {
        let plans = lock(&state.plans);
        plans.get(id).cloned().ok_or_else(|| AppError::new(ErrorKind::NotFound, "This comparison is out of date.").hint("Compare the folders again."))?
    };
    for (i, a) in changes {
        let row = plan.rows.get_mut(i).ok_or_else(|| AppError::invalid("Unknown row."))?;
        // Leaving something alone is always possible.
        if a != Action::None && !row.allowed.contains(&a) {
            return Err(AppError::invalid(format!("That is not possible for “{}”.", row.path)));
        }
        row.action = a;
    }
    Ok(plan)
}

/// Faults that would only show once the files are live. Reads pages on this PC
/// and changes nothing.
#[tauri::command]
pub async fn sync_check(state: App<'_>, id: String, changes: Vec<(usize, Action)>) -> Result<Vec<Finding>> {
    let p = chosen(&state, &id, changes)?;
    let to_right = p.right.0 != LOCAL && (p.left.0 == LOCAL || p.rows.iter().any(|r| r.action == Action::CopyRight));
    let (src, dst) = if to_right { (&p.left, &p.right) } else { (&p.right, &p.left) };
    let mut texts = vec![];
    if src.0 == LOCAL {
        let here = state.hub.get(LOCAL).await?;
        let comes = if to_right { Action::CopyRight } else { Action::CopyLeft };
        let mut room = 50 * PAGE_LIMIT;
        for r in p.rows.iter().filter(|r| r.action == comes && !r.dir && preflight::is_page(&r.path)) {
            let Some(e) = (if to_right { &r.left } else { &r.right }) else { continue };
            let size = e.size.unwrap_or(0);
            if size == 0 || size > PAGE_LIMIT || size > room {
                continue;
            }
            room -= size;
            // A file that cannot be read is reported by the delivery itself.
            if let Ok(b) = read_all(&*here, &e.path, 0, size).await {
                texts.push((r.path.clone(), String::from_utf8_lossy(&b).into_owned()));
            }
        }
    }
    let (exclude, root) = (p.exclude, dst.1.clone());
    tauri::async_runtime::spawn_blocking(move || preflight::check(&p.rows, &p.names, &texts, &exclude, &root, to_right))
        .await
        .map_err(|e| AppError::internal(e.to_string()))
}

/// `changes` are the rows the user switched, by position.
#[tauri::command]
pub async fn sync_apply(state: App<'_>, id: String, changes: Vec<(usize, Action)>, slip: Slip) -> Result<Vec<String>> {
    let SavedPlan { left, right, rows, route, .. } = chosen(&state, &id, changes)?;
    let o = orders(&rows, (left.0, &left.1), (right.0, &right.1));
    let web = if slip.web.trim().is_empty() { None } else { Some(sitecheck::check_address(&slip.web)?) };
    let note = Some(slip.note.trim().chars().take(2000).collect::<String>()).filter(|n| !n.is_empty());
    // What goes to a server goes live together.
    let mut delivery = [None, None];
    for (d, site) in delivery.iter_mut().zip([left.0, right.0]) {
        if site != LOCAL {
            *d = Some(Delivery { stages: state.hub.get(site).await?.caps().temp_rename, note: note.clone(), web: web.clone() });
        }
    }
    let voyage = |to_right: bool| {
        let (src, dst) = if to_right { (&left, &right) } else { (&right, &left) };
        let windows = crate::platform::FOLDS_CASE && (left.0 == LOCAL || right.0 == LOCAL);
        let leg = |route| Leg { route, to_right, src_root: src.1.clone(), dst_root: dst.1.clone(), windows };
        Voyage { route: route.map(leg), delivery: delivery[usize::from(to_right)].clone(), ..Voyage::new("sync") }
    };
    let mut batches = vec![];
    if !o.to_right.is_empty() {
        batches.push(state.queue.add_as(left.0, right.0, &o.to_right, &voyage(true))?);
    }
    if !o.to_left.is_empty() {
        batches.push(state.queue.add_as(right.0, left.0, &o.to_left, &voyage(false))?);
    }
    if let Some(r) = route {
        state.routes.used(r)?;
        let saved = state.routes.get(r)?;
        if saved.web != web {
            state.routes.save(&Route { web, ..saved })?;
        }
    }
    lock(&state.plans).remove(&id);
    Ok(batches)
}
