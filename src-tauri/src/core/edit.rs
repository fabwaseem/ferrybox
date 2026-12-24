// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Open a remote file in a local program and send it back whenever it is saved.
//! If someone else changed it on the server meanwhile, nothing is overwritten.

use super::engine::{self, ConflictRule, FileJob, Observer, Options, Outcome, Target, Transfer};
use super::logbook::{Logbook, Voyage};
use super::queue::Queue;
use super::remote::local::{LocalRemote, from_native, native};
use super::remote::{Fingerprint, Remote, path};
use super::sites::{Connector, Hub};
use crate::db::{Db, now_ms};
use crate::error::{AppError, ErrorKind, Result};
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use tokio::sync::{broadcast, mpsc};
use tokio_util::sync::CancellationToken;

const LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EditState {
    /// The server has exactly what is on this PC.
    Synced,
    Uploading,
    /// Changed here, not sent yet.
    Changed,
    /// Changed here and on the server.
    Conflict,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Edit {
    pub id: String,
    pub site: i64,
    pub path: String,
    pub name: String,
    pub local: String,
    pub state: EditState,
    pub message: Option<String>,
    pub saves: u32,
    pub updated: i64,
    base: Fingerprint,
    hash: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Answer {
    /// Replace the version on the server with mine.
    Overwrite,
    /// Drop my changes and load the server's version.
    Reload,
    /// Keep both: save mine under a new name next to it.
    SaveCopy,
}

struct Silent;
impl Observer for Silent {
    fn progress(&self, _: u64, _: u64) {}
    fn save(&self, _: &FileJob) -> Result<()> {
        Ok(())
    }
}

/// Writes a save down in the logbook, as a trip of its own.
struct Noted<'a> {
    log: &'a Logbook,
    trip: &'a str,
}
#[async_trait::async_trait]
impl Observer for Noted<'_> {
    fn progress(&self, _: u64, _: u64) {}
    fn save(&self, _: &FileJob) -> Result<()> {
        Ok(())
    }
    async fn keep(&self, dst: &dyn Remote, job: &FileJob, stop: &CancellationToken) -> Result<()> {
        self.log.before_write(self.trip, self.trip, dst, job, stop).await
    }
}

pub struct Editor {
    log: std::sync::OnceLock<Arc<Logbook>>,
    dir: PathBuf,
    db: Db,
    hub: Arc<Hub>,
    queue: Arc<Queue>,
    edits: Mutex<BTreeMap<String, Edit>>,
    changes: broadcast::Sender<Vec<Edit>>,
    _watcher: Mutex<Option<RecommendedWatcher>>,
}

fn hash_file(p: &Path) -> Result<String> {
    let mut f = std::fs::File::open(p)?;
    let mut h = Sha256::new();
    let mut buf = vec![0; 256 * 1024];
    loop {
        let n = std::io::Read::read(&mut f, &mut buf)?;
        if n == 0 {
            return Ok(hex::encode(h.finalize()));
        }
        h.update(&buf[..n]);
    }
}

impl Editor {
    pub fn new(dir: PathBuf, db: Db, hub: Arc<Hub>, queue: Arc<Queue>) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&dir)?;
        let mut edits: BTreeMap<String, Edit> = db.get_setting("edits")?.unwrap_or_default();
        // Files left open last time: find out whether they were changed since.
        edits.retain(|_, e| native(&e.local).exists());
        for e in edits.values_mut() {
            if hash_file(&native(&e.local)).is_ok_and(|h| h != e.hash) {
                e.state = EditState::Changed;
                e.message = Some("Changed while Ferrybox was closed.".into());
            } else if e.state != EditState::Conflict {
                e.state = EditState::Synced;
            }
        }
        Ok(Arc::new(Self { log: Default::default(), dir, db, hub, queue, edits: Mutex::new(edits), changes: broadcast::channel(32).0, _watcher: Mutex::default() }))
    }

    pub fn log_to(&self, l: Arc<Logbook>) {
        let _ = self.log.set(l);
    }
    fn lock(&self) -> MutexGuard<'_, BTreeMap<String, Edit>> {
        self.edits.lock().unwrap_or_else(PoisonError::into_inner)
    }
    pub fn subscribe(&self) -> broadcast::Receiver<Vec<Edit>> {
        self.changes.subscribe()
    }
    /// Where the editable copy is.
    pub fn local(&self, id: &str) -> Result<String> {
        Ok(self.get(id)?.local)
    }
    pub fn list(&self) -> Vec<Edit> {
        self.lock().values().cloned().collect()
    }
    fn get(&self, id: &str) -> Result<Edit> {
        self.lock().get(id).cloned().ok_or_else(|| AppError::new(ErrorKind::NotFound, "This file is not open any more."))
    }
    fn put(&self, mut e: Edit) -> Result<()> {
        e.updated = now_ms();
        self.lock().insert(e.id.clone(), e);
        self.announce()
    }
    fn announce(&self) -> Result<()> {
        let _ = self.changes.send(self.list());
        let all = self.lock().clone();
        self.db.set_setting("edits", &all)
    }

    /// Start watching. Saves are picked up half a second after the last write.
    pub fn watch(self: &Arc<Self>) -> Result<()> {
        let (tx, mut rx) = mpsc::unbounded_channel::<PathBuf>();
        let fail = |e: notify::Error| AppError::internal(format!("Ferrybox cannot watch for saved files: {e}"));
        let mut w = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            if let Ok(ev) = ev {
                for p in ev.paths {
                    let _ = tx.send(p);
                }
            }
        })
        .map_err(fail)?;
        w.watch(&self.dir, RecursiveMode::Recursive).map_err(fail)?;
        *self._watcher.lock().unwrap_or_else(PoisonError::into_inner) = Some(w);
        let me = self.clone();
        tokio::spawn(async move {
            while let Some(first) = rx.recv().await {
                let mut seen = vec![first];
                while let Ok(Some(p)) = tokio::time::timeout(Duration::from_millis(500), rx.recv()).await {
                    seen.push(p);
                }
                let mut ids: Vec<String> = seen
                    .iter()
                    .filter_map(|p| Some(p.strip_prefix(&me.dir).ok()?.components().next()?.as_os_str().to_string_lossy().into_owned()))
                    .collect();
                ids.sort();
                ids.dedup();
                for id in ids {
                    me.saved(&id).await;
                }
            }
        });
        Ok(())
    }

    async fn saved(&self, id: &str) {
        let Ok(e) = self.get(id) else { return };
        // The editor may still hold the file for a moment.
        for _ in 0..10 {
            match hash_file(&native(&e.local)) {
                Ok(h) if h == e.hash => return,
                Ok(_) => break,
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            }
        }
        if e.state == EditState::Conflict {
            return;
        }
        if let Err(err) = self.upload(id, ConflictRule::Ask).await {
            tracing::warn!(error = %err, "edited file was not uploaded");
        }
    }

    /// Fetch the file and return where it is. The caller opens it.
    pub async fn open(&self, site: i64, remote_path: &str) -> Result<Edit> {
        let open = self.lock().values().find(|e| e.site == site && e.path == remote_path).cloned();
        if let Some(e) = open {
            return Ok(e);
        }
        let remote = self.hub.get(site).await?;
        let there = remote.stat(remote_path).await?.ok_or_else(|| AppError::not_found(remote_path))?;
        if !there.is_file_like() {
            return Err(AppError::invalid("Only files can be edited."));
        }
        if there.size.unwrap_or(0) > LIMIT {
            return Err(AppError::invalid("This file is larger than 64 MB.").hint("Download it, edit it, then upload it again."));
        }
        let id = uuid::Uuid::new_v4().simple().to_string();
        let folder = self.dir.join(&id);
        std::fs::create_dir_all(&folder)?;
        let local = from_native(&folder.join(path::safe_local_name(&there.name)))?;
        let mut e = Edit {
            id,
            site,
            path: remote_path.into(),
            name: there.name.clone(),
            local,
            state: EditState::Synced,
            message: None,
            saves: 0,
            updated: 0,
            base: there.fingerprint(),
            hash: String::new(),
        };
        self.fetch(&*remote, &mut e).await.inspect_err(|_| {
            let _ = std::fs::remove_dir_all(&folder);
        })?;
        self.put(e.clone())?;
        Ok(e)
    }

    async fn fetch(&self, remote: &dyn Remote, e: &mut Edit) -> Result<()> {
        let there = remote.stat(&e.path).await?.ok_or_else(|| AppError::not_found(&e.path))?;
        let mut job = FileJob {
            src_path: e.path.clone(),
            dst_path: e.local.clone(),
            rule: ConflictRule::Overwrite,
            tag: "edit".into(),
            ..Default::default()
        };
        self.run(remote, &LocalRemote, &mut job, &Silent).await?;
        e.base = there.fingerprint();
        e.hash = hash_file(&native(&e.local))?;
        Ok(())
    }

    async fn run(&self, src: &dyn Remote, dst: &dyn Remote, job: &mut FileJob, observer: &dyn Observer) -> Result<Outcome> {
        let options = Options { keep_times: false, verify_content: false };
        let stop = CancellationToken::new();
        let t = Transfer { src, dst, options, limiter: &self.queue.limiter, stop: &stop, observer };
        let mut tries = 0;
        loop {
            tries += 1;
            match t.run(job).await {
                Err(e) if e.kind == ErrorKind::SourceChanged && tries < 5 => tokio::time::sleep(Duration::from_millis(300)).await,
                r => return r,
            }
        }
    }

    pub async fn upload(&self, id: &str, rule: ConflictRule) -> Result<()> {
        let mut e = self.get(id)?;
        e.state = EditState::Uploading;
        e.message = None;
        self.put(e.clone())?;
        let result = match self.send(&e, rule).await {
            Err(x) if x.is_connection() => {
                // The line may simply have gone quiet while the user was typing.
                self.hub.drop_site(e.site);
                self.send(&e, rule).await
            }
            r => r,
        };
        match result {
            Ok(Some((target, base, hash))) => {
                e.path = target;
                e.name = path::name(&e.path).into();
                (e.base, e.hash) = (base, hash);
                e.state = EditState::Synced;
                e.saves += 1;
                self.put(e)
            }
            Ok(None) => {
                e.state = EditState::Conflict;
                e.message = Some("Someone changed this file on the server while you were editing.".into());
                self.put(e)
            }
            Err(x) => {
                e.state = EditState::Failed;
                e.message = Some(x.message.clone());
                self.put(e)?;
                Err(x)
            }
        }
    }

    /// `None` when the server's version is not the one we started from.
    async fn send(&self, e: &Edit, rule: ConflictRule) -> Result<Option<(String, Fingerprint, String)>> {
        let remote = self.hub.get(e.site).await?;
        let hash = hash_file(&native(&e.local))?;
        let mut job = FileJob {
            src_path: e.local.clone(),
            dst_path: e.path.clone(),
            rule,
            tag: e.id.chars().take(8).collect(),
            target: if rule == ConflictRule::KeepBoth { Target::Unknown } else { Target::Present(e.base.clone()) },
            ..Default::default()
        };
        let trip = uuid::Uuid::new_v4().to_string();
        let outcome = match self.log.get() {
            Some(log) => {
                self.db.with(|c| {
                    let tx = c.transaction()?;
                    log.open(&tx, &trip, e.site, &Voyage::new("edit"))?;
                    tx.commit()?;
                    Ok(())
                })?;
                self.run(&LocalRemote, &*remote, &mut job, &Noted { log, trip: &trip }).await
            }
            None => self.run(&LocalRemote, &*remote, &mut job, &Silent).await,
        };
        match outcome {
            Ok(Outcome::Done { .. }) => {
                let now = remote.stat(&job.dst_path).await?.ok_or_else(|| AppError::not_found(&job.dst_path))?;
                if let Some(l) = self.log.get() {
                    l.done(&trip, Some(now.fingerprint()), None, None)?;
                }
                Ok(Some((job.dst_path, now.fingerprint(), hash)))
            }
            other => {
                let _ = engine::cleanup(&*remote, &job).await;
                if let Some(l) = self.log.get() {
                    let _ = l.forget(&trip);
                }
                match other {
                    Ok(Outcome::NeedsDecision { .. }) => Ok(None),
                    Ok(_) => Err(AppError::cancelled()),
                    Err(e) => Err(e),
                }
            }
        }
    }

    pub async fn answer(&self, id: &str, answer: Answer) -> Result<()> {
        match answer {
            Answer::Overwrite => self.upload(id, ConflictRule::Overwrite).await,
            Answer::SaveCopy => self.upload(id, ConflictRule::KeepBoth).await,
            Answer::Reload => {
                let mut e = self.get(id)?;
                let remote = self.hub.get(e.site).await?;
                self.fetch(&*remote, &mut e).await?;
                e.state = EditState::Synced;
                e.message = None;
                self.put(e)
            }
        }
    }

    /// Stop editing and remove the local copy. Unsent changes need `discard`.
    pub fn close(&self, id: &str, discard: bool) -> Result<()> {
        let e = self.get(id)?;
        let unsent = e.state != EditState::Synced || hash_file(&native(&e.local)).is_ok_and(|h| h != e.hash);
        if unsent && !discard {
            return Err(AppError::new(ErrorKind::Conflict, format!("“{}” has changes that were not uploaded.", e.name)));
        }
        // The folder name is our own id, never something from a server.
        let folder = self.dir.join(&e.id);
        if folder.starts_with(&self.dir) && folder != self.dir {
            match std::fs::remove_dir_all(&folder) {
                Err(x) if x.kind() != std::io::ErrorKind::NotFound => return Err(x.into()),
                _ => {}
            }
        }
        self.lock().remove(id);
        self.announce()
    }
}
