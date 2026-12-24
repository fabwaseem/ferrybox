// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use super::{App, ask, check_name, clean, clean_all};
use crate::core::engine::{ConflictRule, Target};
use crate::core::logbook::Voyage;
use crate::core::queue::Item;
use crate::core::remote::s3::ObjectInfo;
use crate::core::remote::{EntryKind, Entry, WriteMeta, path, remove_all};
use crate::core::sites::{Connector, LOCAL};
use crate::error::{AppError, ErrorKind, Result};
use crate::platform;
use serde::Serialize;
use std::time::Duration;
use tauri::ipc::Channel;

#[derive(Serialize)]
pub struct Listing {
    path: String,
    entries: Vec<Entry>,
}

#[tauri::command]
pub async fn list_dir(state: App<'_>, site: i64, path: String) -> Result<Listing> {
    let p = clean(site, &path)?;
    let mut entries = ask!(state, site, |r| r.list(&p).await)?;
    // Our own half-finished files are shown in the transfer strip instead.
    entries.retain(|e| !path::is_ours(&e.name));
    Ok(Listing { path: p, entries })
}

#[tauri::command]
pub async fn make_dir(state: App<'_>, site: i64, dir: String, name: String) -> Result<String> {
    check_name(site, &name)?;
    let p = path::join(&clean(site, &dir)?, &name);
    let remote = state.hub.get(site).await?;
    if remote.stat(&p).await?.is_some() {
        return Err(AppError::new(ErrorKind::AlreadyExists, format!("“{name}” already exists here.")).hint("Choose another name."));
    }
    remote.mkdir(&p).await?;
    Ok(p)
}

#[tauri::command]
pub async fn make_file(state: App<'_>, site: i64, dir: String, name: String) -> Result<String> {
    check_name(site, &name)?;
    let p = path::join(&clean(site, &dir)?, &name);
    let remote = state.hub.get(site).await?;
    if remote.stat(&p).await?.is_some() {
        return Err(AppError::new(ErrorKind::AlreadyExists, format!("“{name}” already exists here.")).hint("Choose another name."));
    }
    remote.open_write(&p, None, WriteMeta::default()).await?.writer.finish().await?;
    Ok(p)
}

/// Rename, or move to another folder on the same side.
#[tauri::command]
pub async fn rename(state: App<'_>, site: i64, from: String, to: String) -> Result<()> {
    let (from, to) = (clean(site, &from)?, clean(site, &to)?);
    check_name(site, path::name(&to))?;
    if from == to {
        return Ok(());
    }
    if path::is_inside(&from, &to) {
        return Err(AppError::invalid("A folder cannot be moved into itself."));
    }
    let remote = state.hub.get(site).await?;
    // On Windows, changing only the case finds the file itself.
    let same_file = site == LOCAL && from.to_lowercase() == to.to_lowercase();
    if !same_file && remote.stat(&to).await?.is_some() {
        return Err(AppError::new(ErrorKind::AlreadyExists, format!("“{}” already exists there.", path::name(&to))).hint("Choose another name."));
    }
    remote.rename(&from, &to, false).await
}

/// Local files go to the Recycle Bin or trash. Servers have none: with `keep` the files
/// go through the transfer list, which copies each to this computer before it goes.
#[tauri::command]
pub async fn delete(state: App<'_>, site: i64, paths: Vec<String>, keep: bool, op: String, progress: Channel<u64>) -> Result<u64> {
    let paths = clean_all(site, &paths)?;
    if paths.iter().any(|p| path::is_root(p) || path::parent(p) == "/" && site == LOCAL) {
        return Err(AppError::invalid(if cfg!(windows) || site != LOCAL { "A whole drive cannot be deleted." } else { "Folders at the top of the disk belong to the system and cannot be deleted here." }));
    }
    if site == LOCAL {
        let n = paths.len() as u64;
        tauri::async_runtime::spawn_blocking(move || platform::recycle(&paths)).await.map_err(|e| AppError::internal(e.to_string()))??;
        return Ok(n);
    }
    let op = state.op(&op);
    let remote = state.hub.get(site).await?;
    if keep {
        let mut items = vec![];
        for p in &paths {
            let Some(e) = remote.stat(p).await? else { continue };
            let mut todo = vec![e];
            let mut found = vec![];
            while let Some(e) = todo.pop() {
                if op.stop.is_cancelled() {
                    return Err(AppError::cancelled());
                }
                if e.kind == EntryKind::Dir {
                    todo.extend(remote.list(&e.path).await?);
                }
                found.push(Item { expect_target: Some(Target::Present(e.fingerprint())), dst_path: e.path.clone(), src_path: String::new(), kind: "delete", ..Item::copy(&e, String::new(), ConflictRule::Ask) });
                let _ = progress.send((items.len() + found.len()) as u64);
            }
            // Contents before the folder they are in.
            found.reverse();
            items.append(&mut found);
        }
        if !items.is_empty() {
            state.queue.add_as(LOCAL, site, &items, &Voyage::new("delete"))?;
        }
        return Ok(items.len() as u64);
    }
    let mut total = 0;
    for p in &paths {
        let Some(e) = remote.stat(p).await? else { continue };
        let before = total;
        total += remove_all(&*remote, &e, &op.stop, &|n| {
            let _ = progress.send(before + n);
        })
        .await?;
    }
    Ok(total)
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Size {
    files: u64,
    folders: u64,
    bytes: u64,
}

#[tauri::command]
pub async fn folder_size(state: App<'_>, site: i64, paths: Vec<String>, op: String, progress: Channel<Size>) -> Result<Size> {
    let mut stack = clean_all(site, &paths)?;
    let op = state.op(&op);
    let remote = state.hub.get(site).await?;
    let mut out = Size::default();
    let mut told = std::time::Instant::now();
    while let Some(dir) = stack.pop() {
        if op.stop.is_cancelled() {
            return Err(AppError::cancelled());
        }
        for e in remote.list(&dir).await? {
            if e.kind == EntryKind::Dir {
                out.folders += 1;
                stack.push(e.path);
            } else {
                out.files += 1;
                out.bytes += e.size.unwrap_or(0);
            }
        }
        if told.elapsed() > Duration::from_millis(150) {
            told = std::time::Instant::now();
            let _ = progress.send(out.clone());
        }
    }
    Ok(out)
}

/// `dir_mode` is only used for folders found on the way when `recursive` is set.
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn set_mode(state: App<'_>, site: i64, paths: Vec<String>, mode: u32, dir_mode: u32, recursive: bool, op: String, progress: Channel<u64>) -> Result<u64> {
    if mode > 0o7777 || dir_mode > 0o7777 {
        return Err(AppError::invalid("Permissions go from 000 to 7777."));
    }
    let op = state.op(&op);
    let remote = state.hub.get(site).await?;
    let mut done = 0;
    let mut dirs = vec![];
    let mut stack = vec![];
    for p in clean_all(site, &paths)? {
        let e = remote.stat(&p).await?.ok_or_else(|| AppError::not_found(&p))?;
        stack.push((e, true));
    }
    while let Some((e, chosen)) = stack.pop() {
        if op.stop.is_cancelled() {
            return Err(AppError::cancelled());
        }
        if e.kind == EntryKind::Dir && recursive {
            for c in remote.list(&e.path).await? {
                stack.push((c, false));
            }
            dirs.push(e.path);
        } else if e.kind != EntryKind::Symlink || chosen {
            // Links found on the way are left alone: the change would hit their target.
            remote.set_mode(&e.path, mode).await?;
            done += 1;
            let _ = progress.send(done);
        }
    }
    // Folders last, in case the new mode takes away our own access.
    for d in dirs.iter().rev() {
        remote.set_mode(d, dir_mode).await?;
        done += 1;
        let _ = progress.send(done);
    }
    Ok(done)
}

#[tauri::command]
pub async fn reveal(path: String) -> Result<()> {
    platform::reveal(&clean(LOCAL, &path)?)
}

fn not_s3() -> AppError {
    AppError::unsupported("object details")
}

#[tauri::command]
pub async fn object_info(state: App<'_>, site: i64, path: String) -> Result<ObjectInfo> {
    let p = clean(site, &path)?;
    ask!(state, site, |r| r.as_s3().ok_or_else(not_s3)?.info(&p).await)
}

#[tauri::command]
pub async fn object_update(state: App<'_>, site: i64, path: String, info: ObjectInfo) -> Result<ObjectInfo> {
    let p = clean(site, &path)?;
    let remote = state.hub.get(site).await?;
    let s3 = remote.as_s3().ok_or_else(not_s3)?;
    s3.update_info(&p, &info).await?;
    s3.info(&p).await
}

#[tauri::command]
pub async fn presign(state: App<'_>, site: i64, paths: Vec<String>, seconds: u64) -> Result<Vec<String>> {
    if !(60..=604_800).contains(&seconds) {
        return Err(AppError::invalid("A link can last from one minute to seven days."));
    }
    let remote = state.hub.get(site).await?;
    let s3 = remote.as_s3().ok_or_else(|| AppError::unsupported("share links"))?;
    let mut out = vec![];
    for p in clean_all(site, &paths)? {
        out.push(s3.presign(&p, Duration::from_secs(seconds)).await?);
    }
    Ok(out)
}
