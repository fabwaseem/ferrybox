// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Dragging files out of the window into another program. Windows only.

use super::{App, clean_all};
use crate::core::remote::{ByteStream, EntryKind, path};
use crate::core::sites::{Connector, LOCAL};
use crate::error::{AppError, Result};
use crate::platform::{self, OutFile};
use futures::StreamExt;
use std::sync::{Arc, OnceLock};
use tauri::WebviewWindow;

/// Blocking view of a download, for the thread that serves another program.
struct Download {
    rt: tokio::runtime::Handle,
    stream: ByteStream,
    rest: bytes::Bytes,
    left: u64,
    limiter: Arc<crate::core::queue::Queue>,
}

impl std::io::Read for Download {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        while self.rest.is_empty() {
            match self.rt.block_on(self.stream.next()) {
                Some(Ok(b)) => {
                    self.rt.block_on(self.limiter.limiter.take(b.len()));
                    self.rest = b;
                }
                Some(Err(e)) => return Err(std::io::Error::other(e)),
                None if self.left > 0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
                None => return Ok(0),
            }
        }
        let n = out.len().min(self.rest.len());
        out[..n].copy_from_slice(&self.rest.split_to(n));
        self.left = self.left.saturating_sub(n as u64);
        Ok(n)
    }
}

const MOST_FILES: usize = 20_000;

/// The pointer left the window while dragging: hand over to Windows.
#[tauri::command]
pub async fn drag_out(window: WebviewWindow, state: App<'_>, site: i64, paths: Vec<String>) -> Result<()> {
    let paths = clean_all(site, &paths)?;
    let prepared = if site == LOCAL {
        platform::drag_local(&paths)?
    } else {
        let remote = state.hub.get(site).await?;
        let rt = tokio::runtime::Handle::current();
        let queue = state.queue.clone();
        let files: Arc<OnceLock<Vec<(String, u64)>>> = Arc::default();
        let (r1, rt1, f1) = (remote.clone(), rt.clone(), files.clone());
        let list = Box::new(move || {
            let found = rt1.block_on(async {
                let mut out: Vec<(String, OutFile)> = vec![];
                let mut stack = vec![];
                for p in &paths {
                    let e = r1.stat(p).await?.ok_or_else(|| AppError::not_found(p))?;
                    let name = path::safe_local_name(&e.name);
                    stack.push((e, name));
                }
                while let Some((e, name)) = stack.pop() {
                    if out.len() >= MOST_FILES {
                        return Err(AppError::invalid("That is too much to drag at once.").hint("Copy it to the other side instead."));
                    }
                    // Windows cuts longer names in this kind of list.
                    if name.encode_utf16().count() > 259 {
                        return Err(AppError::invalid("A path in this folder is too long to drag.").hint("Copy it to the other side instead."));
                    }
                    if e.kind == EntryKind::Dir {
                        for c in r1.list(&e.path).await? {
                            let n = format!("{name}\\{}", path::safe_local_name(&c.name));
                            stack.push((c, n));
                        }
                    }
                    let f = OutFile { name, dir: e.kind == EntryKind::Dir, size: e.size.unwrap_or(0), mtime: e.mtime };
                    out.push((e.path, f));
                }
                Ok(out)
            })?;
            let _ = f1.set(found.iter().map(|(p, f)| (p.clone(), f.size)).collect());
            Ok(found.into_iter().map(|(_, f)| f).collect())
        });
        let open = Arc::new(move |n: usize| {
            let (p, size) = files.get().and_then(|f| f.get(n)).cloned().ok_or_else(|| AppError::internal("Unknown file."))?;
            let stream = rt.block_on(remote.read(&p, 0, None))?;
            Ok(Box::new(Download { rt: rt.clone(), stream, rest: bytes::Bytes::new(), left: size, limiter: queue.clone() }) as Box<dyn std::io::Read + Send>)
        });
        platform::drag_virtual(list, open)?
    };
    window.run_on_main_thread(move || prepared.start()).map_err(|e| AppError::internal(e.to_string()))
}
