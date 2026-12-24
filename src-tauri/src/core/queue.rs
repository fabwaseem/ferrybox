// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! The transfer queue. Every job lives in SQLite, so closing the app, a crash or
//! a power cut leaves nothing worse than a job that continues where it was.

use super::engine::{self, ConflictRule, FileJob, Observer, Options, Outcome, Target, Transfer};
use super::limiter::Limiter;
use super::logbook::{Logbook, Voyage};
use super::sitecheck::{self, Look};
use super::remote::{Entry, EntryKind, Fingerprint, Remote, mkdir_all, path};
use super::sites::{Connector, LOCAL};
use crate::db::{Db, now_ms};
use crate::error::{AppError, ErrorKind, Result};
use futures::StreamExt;
use rusqlite::{OptionalExtension, Row, Transaction, params};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};
use std::time::{Duration, Instant};
use tokio::sync::{Notify, broadcast};
use tokio_util::sync::CancellationToken;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobRow {
    pub id: i64,
    pub batch: String,
    /// `file`, `dir`, `mkdir` or `delete`.
    pub kind: String,
    pub src_site: i64,
    pub dst_site: i64,
    pub src_path: String,
    pub dst_path: String,
    pub name: String,
    pub size: u64,
    pub done: u64,
    /// queued, running, paused, conflict, failed, done, skipped, cancelled
    pub state: String,
    pub message: Option<String>,
    pub attempts: u32,
    pub finished: Option<i64>,
    /// For conflicts: both files, so the user can compare them.
    pub conflict: Option<Conflict>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Conflict {
    pub source: Entry,
    pub target: Entry,
}

/// What is stored in `jobs.detail`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Detail {
    file: FileJob,
    conflict: Option<Conflict>,
}

struct Job {
    row: JobRow,
    detail: Detail,
}

const COLS: &str =
    "id, batch, kind, src_site, dst_site, src_path, dst_path, name, size, done, state, message, attempts, finished, detail";

fn read(r: &Row<'_>) -> rusqlite::Result<Job> {
    let raw: String = r.get(14)?;
    let detail: Detail = serde_json::from_str(&raw).unwrap_or_default();
    let row = JobRow {
        id: r.get(0)?,
        batch: r.get(1)?,
        kind: r.get(2)?,
        src_site: r.get(3)?,
        dst_site: r.get(4)?,
        src_path: r.get(5)?,
        dst_path: r.get(6)?,
        name: r.get(7)?,
        size: r.get(8)?,
        done: r.get(9)?,
        state: r.get(10)?,
        message: r.get(11)?,
        attempts: r.get(12)?,
        finished: r.get(13)?,
        conflict: detail.conflict.clone(),
    };
    Ok(Job { row, detail })
}

/// One thing to copy or delete.
#[derive(Debug, Clone)]
pub struct Item {
    pub kind: &'static str,
    pub src_path: String,
    pub dst_path: String,
    pub size: u64,
    pub rule: ConflictRule,
    /// Set by sync: what the preview showed, on both sides.
    pub expect_source: Option<Fingerprint>,
    pub expect_target: Option<Target>,
    pub storage_class: Option<String>,
    /// Permissions for a file that is put back.
    pub mode: Option<u32>,
}

impl Item {
    pub fn copy(e: &Entry, dst_path: String, rule: ConflictRule) -> Self {
        Self {
            kind: if e.is_dir_like() { "dir" } else { "file" },
            src_path: e.path.clone(),
            dst_path,
            size: e.size.unwrap_or(0),
            rule,
            expect_source: None,
            expect_target: None,
            storage_class: None,
            mode: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Counts {
    pub queued: u64,
    pub running: u64,
    pub paused: u64,
    pub conflict: u64,
    pub failed: u64,
    pub done: u64,
    pub skipped: u64,
    /// Waiting on the server for the rest of a delivery.
    pub ready: u64,
    pub cancelled: u64,
    /// Bytes still to move.
    pub bytes_left: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Active {
    pub id: i64,
    pub name: String,
    pub kind: String,
    pub src_site: i64,
    pub dst_site: i64,
    pub src_path: String,
    pub dst_path: String,
    pub size: u64,
    pub done: u64,
    pub rate: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tick {
    pub active: Vec<Active>,
    pub counts: Counts,
    pub held: bool,
    pub rate: u64,
    /// Rows changed state, so lists should be read again.
    pub changed: bool,
    /// Folders whose content changed: site and path.
    pub touched: Vec<(i64, String)>,
    /// Sites that need the user before their jobs can go on.
    pub blocked: Vec<Blocked>,
    /// Transfers that stopped part of the way, so the user can see how far they got.
    pub moored: Vec<Active>,
    /// Set while transfers wait for a lost connection to come back.
    pub retrying: Option<Retrying>,
    /// The delivery under way, or the last one that finished.
    pub delivery: Option<Delivering>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Delivering {
    pub trip: String,
    pub site: i64,
    pub route: Option<String>,
    /// `loading`: nothing is visible yet. `switching`, `done`, or `off` when called off.
    pub stage: String,
    pub files: u64,
    /// Proven and waiting out of sight.
    pub aboard: u64,
    pub live: u64,
    pub trouble: u64,
    /// Files read back and found equal.
    pub proven: u64,
    pub web: Option<String>,
    pub before: Option<Look>,
    pub after: Option<Look>,
    pub undone: bool,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Retrying {
    pub count: u64,
    /// Milliseconds until the next try.
    pub in_ms: i64,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Blocked {
    pub site: i64,
    pub error: AppError,
}

struct Running {
    stop: CancellationToken,
    /// What to do with the job once it has stopped.
    then: Arc<Mutex<&'static str>>,
    row: JobRow,
    done: Arc<AtomicU64>,
    size: Arc<AtomicU64>,
    /// Recent position samples for the speed.
    samples: Vec<(Instant, u64)>,
}

#[derive(Debug, Clone, Copy)]
pub struct QueueSettings {
    pub parallel: usize,
    pub keep_times: bool,
    pub verify_content: bool,
    pub max_attempts: u32,
}

impl Default for QueueSettings {
    fn default() -> Self {
        Self { parallel: 4, keep_times: true, verify_content: false, max_attempts: 10 }
    }
}

pub struct Queue {
    db: Db,
    hub: Arc<dyn Connector>,
    pub limiter: Limiter,
    settings: Mutex<QueueSettings>,
    running: Mutex<HashMap<i64, Running>>,
    blocked: Mutex<HashMap<i64, AppError>>,
    touched: Mutex<HashSet<(i64, String)>>,
    held: AtomicBool,
    dirty: AtomicBool,
    closing: AtomicBool,
    wake: Notify,
    in_flight: AtomicUsize,
    ticks: broadcast::Sender<Tick>,
    logbook: OnceLock<Arc<Logbook>>,
    /// Deliveries being moved to their next stage, and when to look again.
    moving: Mutex<HashMap<String, Instant>>,
}

struct Watch {
    logbook: Option<Arc<Logbook>>,
    batch: String,
    db: Db,
    id: i64,
    done: Arc<AtomicU64>,
    size: Arc<AtomicU64>,
}

/// Files that visitors open directly, as SQL.
const PAGE: &str = "(lower(dst_path) LIKE '%.html' OR lower(dst_path) LIKE '%.htm' OR lower(dst_path) LIKE '%.php' OR lower(dst_path) LIKE '%/service-worker.js' OR lower(dst_path) LIKE '%/sw.js')";

/// Names the change a job makes in the logbook.
fn owner(id: i64) -> String {
    format!("job-{id}")
}

#[async_trait::async_trait]
impl Observer for Watch {
    async fn keep(&self, dst: &dyn Remote, job: &FileJob, stop: &CancellationToken) -> Result<()> {
        match &self.logbook {
            Some(l) => l.before_write(&self.batch, &owner(self.id), dst, job, stop).await,
            None => Ok(()),
        }
    }
    fn progress(&self, done: u64, size: u64) {
        self.done.store(done, Ordering::Relaxed);
        self.size.store(size, Ordering::Relaxed);
    }
    fn save(&self, job: &FileJob) -> Result<()> {
        let raw = serde_json::to_string(&Detail { file: job.clone(), conflict: None })?;
        self.db.with(|c| {
            c.execute(
                "UPDATE jobs SET detail = ?2, done = ?3, size = ?4, dst_path = ?5 WHERE id = ?1",
                params![self.id, raw, job.checkpoint.offset, job.source.as_ref().map_or(0, |s| s.size), job.dst_path],
            )?;
            Ok(())
        })
    }
}

fn insert(tx: &Transaction<'_>, batch: &str, src: i64, dst: i64, prio: i64, items: &[Item]) -> Result<()> {
    let mut q = tx.prepare_cached(
        "INSERT INTO jobs (batch, kind, src_site, dst_site, src_path, dst_path, name, size, state, prio, detail, created)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 'queued', ?9, ?10, ?11)",
    )?;
    for i in items {
        let tag: String = uuid::Uuid::new_v4().simple().to_string().chars().take(8).collect();
        let file = FileJob {
            src_path: i.src_path.clone(),
            dst_path: i.dst_path.clone(),
            rule: i.rule,
            tag,
            source: i.expect_source.clone(),
            target: i.expect_target.clone().unwrap_or_default(),
            storage_class: i.storage_class.clone(),
            mode: i.mode,
            ..Default::default()
        };
        let shown = if i.kind == "delete" { &i.dst_path } else { &i.src_path };
        let raw = serde_json::to_string(&Detail { file, conflict: None })?;
        q.execute(params![batch, i.kind, src, dst, i.src_path, i.dst_path, path::name(shown), i.size, prio, raw, now_ms()])?;
    }
    Ok(())
}

/// Give two server names that this computer would treat as one file different names.
fn local_names(entries: &[Entry]) -> Vec<String> {
    let mut used = HashSet::new();
    entries
        .iter()
        .map(|e| {
            let base = path::safe_local_name(&e.name);
            let mut name = base.clone();
            let mut n = 2;
            while !used.insert(if crate::platform::FOLDS_CASE { name.to_lowercase() } else { name.clone() }) {
                name = path::numbered(&base, n);
                n += 1;
            }
            name
        })
        .collect()
}

impl Queue {
    pub fn new(db: Db, hub: Arc<dyn Connector>, held: bool) -> Result<Arc<Self>> {
        // Whatever was running when the app went away is simply waiting again.
        db.with(|c| Ok(c.execute("UPDATE jobs SET state = 'queued', not_before = 0 WHERE state = 'running'", [])?))?;
        Ok(Arc::new(Self {
            db,
            hub,
            limiter: Limiter::default(),
            settings: Mutex::default(),
            running: Mutex::default(),
            blocked: Mutex::default(),
            touched: Mutex::default(),
            held: AtomicBool::new(held),
            dirty: AtomicBool::new(true),
            closing: AtomicBool::new(false),
            wake: Notify::new(),
            in_flight: AtomicUsize::new(0),
            ticks: broadcast::channel(64).0,
            logbook: OnceLock::new(),
            moving: Mutex::default(),
        }))
    }

    /// From now on every change is written down and can be undone.
    pub fn log_to(&self, l: Arc<Logbook>) {
        let _ = self.logbook.set(l);
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Tick> {
        self.ticks.subscribe()
    }
    pub fn configure(&self, s: QueueSettings) {
        *lock(&self.settings) = s;
        self.wake.notify_one();
    }
    fn change(&self) {
        self.dirty.store(true, Ordering::Release);
        self.wake.notify_one();
    }
    pub fn is_held(&self) -> bool {
        self.held.load(Ordering::Acquire)
    }

    /// Runs until `close` is called.
    pub async fn run(self: Arc<Self>) {
        let ticker = self.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(Duration::from_millis(200));
            every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            let mut quiet = false;
            while !ticker.closing.load(Ordering::Acquire) {
                every.tick().await;
                let busy = !lock(&ticker.running).is_empty();
                if ticker.dirty.load(Ordering::Acquire) || busy || !quiet {
                    if let Ok(t) = ticker.tick() {
                        let _ = ticker.ticks.send(t);
                    }
                    quiet = !busy;
                }
            }
        });
        while !self.closing.load(Ordering::Acquire) {
            if let Err(e) = self.clone().advance_all() {
                tracing::error!(error = %e, "a delivery could not go on");
            }
            if let Err(e) = self.clone().fill() {
                tracing::error!(error = %e, "queue could not start jobs");
            }
            // The timeout picks up retries whose waiting time has passed.
            let _ = tokio::time::timeout(Duration::from_millis(500), self.wake.notified()).await;
        }
    }

    fn fill(self: Arc<Self>) -> Result<()> {
        loop {
            if self.closing.load(Ordering::Acquire) {
                return Ok(());
            }
            let limit = lock(&self.settings).parallel.clamp(1, 16);
            let Some(job) = self.next(limit)? else { return Ok(()) };
            let row = JobRow { state: "running".into(), ..job.row.clone() };
            let (stop, then) = (CancellationToken::new(), Arc::new(Mutex::new("queued")));
            let run = Running {
                stop: stop.clone(),
                then: then.clone(),
                done: Arc::new(AtomicU64::new(row.done)),
                size: Arc::new(AtomicU64::new(row.size)),
                samples: vec![],
                row,
            };
            let (done, size) = (run.done.clone(), run.size.clone());
            lock(&self.running).insert(job.row.id, run);
            self.in_flight.fetch_add(1, Ordering::AcqRel);
            let me = self.clone();
            tokio::spawn(async move {
                me.work(job, stop, then, done, size).await;
                me.in_flight.fetch_sub(1, Ordering::AcqRel);
                me.change();
            });
        }
    }

    /// Pick the next job whose sites have room, and mark it running.
    fn next(&self, limit: usize) -> Result<Option<Job>> {
        let mut busy: HashMap<i64, usize> = HashMap::new();
        {
            let running = lock(&self.running);
            if running.len() >= limit {
                return Ok(None);
            }
            for r in running.values() {
                *busy.entry(r.row.src_site).or_default() += 1;
                if r.row.dst_site != r.row.src_site {
                    *busy.entry(r.row.dst_site).or_default() += 1;
                }
            }
        }
        let mut avoid: Vec<i64> = lock(&self.blocked).keys().copied().collect();
        avoid.extend(busy.iter().filter(|(s, n)| **s != LOCAL && **n >= self.site_limit(**s)).map(|(s, _)| *s));
        let avoid = serde_json::to_string(&avoid)?;
        self.db.with(|c| {
            let job = c
                .query_row(
                    &format!(
                        "SELECT {COLS} FROM jobs j WHERE state = 'queued' AND not_before <= ?1
                         -- Going live is never left half way, not even by a pause.
                         AND (NOT ?3 OR EXISTS (SELECT 1 FROM trips t WHERE t.id = j.batch AND t.stage = 'switching'))
                         AND src_site NOT IN (SELECT value FROM json_each(?2)) AND dst_site NOT IN (SELECT value FROM json_each(?2))
                         -- Sync only deletes once everything it had to copy has arrived.
                         AND NOT (kind = 'delete' AND EXISTS (SELECT 1 FROM jobs o WHERE o.batch = j.batch
                                  AND o.kind <> 'delete' AND o.state NOT IN ('done', 'skipped')))
                         -- A folder waits for everything inside it, which was added before it.
                         AND NOT (kind = 'delete' AND EXISTS (SELECT 1 FROM jobs o WHERE o.batch = j.batch
                                  AND o.state IN ('queued', 'running', 'paused') AND o.id < j.id
                                  AND substr(o.dst_path, 1, length(j.dst_path) + 1) = j.dst_path || '/'))
                         ORDER BY prio, id LIMIT 1"
                    ),
                    params![now_ms(), avoid, self.is_held()],
                    read,
                )
                .optional()?;
            if let Some(j) = &job {
                c.execute("UPDATE jobs SET state = 'running' WHERE id = ?1", [j.row.id])?;
            }
            Ok(job)
        })
    }

    fn site_limit(&self, site: i64) -> usize {
        self.db
            .with(|c| {
                Ok(c.query_row("SELECT json_extract(config, '$.maxParallel') FROM sites WHERE id = ?1", [site], |r| r.get::<_, i64>(0))
                    .optional()?)
            })
            .ok()
            .flatten()
            .map_or(4, |n| n.clamp(1, 16) as usize)
    }

    async fn connect(&self, site: i64) -> Result<Arc<dyn Remote>> {
        self.hub.get(site).await.inspect_err(|e| {
            // Trying again without the user would only repeat a wrong password
            // and get them locked out.
            let needs_user = matches!(
                e.kind,
                ErrorKind::NeedPassword
                    | ErrorKind::AuthFailed
                    | ErrorKind::HostKeyUnknown
                    | ErrorKind::HostKeyChanged
                    | ErrorKind::CertUntrusted
            );
            if needs_user {
                lock(&self.blocked).insert(site, e.clone());
            }
        })
    }

    async fn work(
        &self,
        mut job: Job,
        stop: CancellationToken,
        then: Arc<Mutex<&'static str>>,
        done: Arc<AtomicU64>,
        size: Arc<AtomicU64>,
    ) {
        let (id, src_site, dst_site) = (job.row.id, job.row.src_site, job.row.dst_site);
        let watch = Watch { logbook: self.logbook.get().cloned(), batch: job.row.batch.clone(), db: self.db.clone(), id, done, size };
        let before = job.detail.file.checkpoint.offset;
        let result = self.attempt(&mut job, &stop, &watch).await;
        lock(&self.touched).insert((dst_site, path::parent(&job.detail.file.dst_path)));

        let mut end = |state: &str, message: Option<String>| {
            job.row.state = state.into();
            job.row.message = message;
        };
        let mut wait = 0;
        match result {
            Ok(Outcome::Done { bytes }) => {
                end("done", None);
                (job.row.done, job.row.size) = (bytes, bytes);
            }
            Ok(Outcome::Staged) => end("ready", None),
            Ok(Outcome::Skipped { reason }) => end("skipped", Some(reason.into())),
            Ok(Outcome::NeedsDecision { source, target }) => {
                end("conflict", Some("A file with this name is already there.".into()));
                job.detail.conflict = Some(Conflict { source, target });
            }
            Ok(Outcome::Stopped) => {
                let next = *lock(&then);
                end(next, None);
            }
            Err(e) if e.kind == ErrorKind::Cancelled => {
                let next = *lock(&then);
                end(next, None);
            }
            Err(e) => {
                if e.is_connection() {
                    self.hub.drop_site(src_site);
                    self.hub.drop_site(dst_site);
                }
                let blocked = {
                    let b = lock(&self.blocked);
                    b.contains_key(&src_site) || b.contains_key(&dst_site)
                };
                let text = match &e.hint {
                    Some(h) => format!("{} {h}", e.message),
                    None => e.message.clone(),
                };
                if blocked {
                    end("queued", Some(text));
                    // A shaky line that still gets further may go on for as long as it takes.
                } else if e.is_transient() && job.detail.file.checkpoint.offset > before {
                    end("queued", Some(text));
                    job.row.attempts = 1;
                    wait = now_ms() + 2000;
                } else if e.is_transient() && job.row.attempts + 1 < lock(&self.settings).max_attempts {
                    end("queued", Some(text));
                    job.row.attempts += 1;
                    // Ten tries with these pauses outlast about three minutes without a network.
                    wait = now_ms() + (1000i64 << job.row.attempts.min(5)).min(30_000);
                } else {
                    end("failed", Some(text));
                    job.row.attempts += 1;
                }
            }
        }
        // Pausing or cancelling can arrive in the last moment of a failing attempt.
        let asked = *lock(&then);
        if job.row.state == "queued" && asked != "queued" {
            job.row.state = asked.into();
        }
        if job.row.state == "cancelled"
            && let Ok(dst) = self.hub.get(dst_site).await
        {
            let _ = engine::cleanup(&*dst, &job.detail.file).await;
        }
        // A change that was not made leaves nothing to undo.
        if matches!(job.row.state.as_str(), "skipped" | "conflict" | "cancelled")
            && let Some(l) = self.logbook.get()
            && let Err(e) = l.forget(&owner(id))
        {
            tracing::warn!(error = %e, "logbook");
        }
        let r = &job.row;
        let over = matches!(r.state.as_str(), "done" | "skipped" | "failed" | "cancelled").then(now_ms);
        let position = if r.state == "done" { r.done } else { job.detail.file.checkpoint.offset };
        let saved = serde_json::to_string(&job.detail).map_err(AppError::from).and_then(|raw| {
            self.db.with(|c| {
                c.execute(
                    "UPDATE jobs SET state = ?2, message = ?3, detail = ?4, done = ?5, size = max(size, ?6), attempts = ?7,
                     not_before = ?8, finished = ?9, dst_path = ?10 WHERE id = ?1",
                    params![id, r.state, r.message, raw, position, r.size, r.attempts, wait, over, job.detail.file.dst_path],
                )?;
                Ok(())
            })
        });
        if let Err(e) = saved {
            tracing::error!(error = %e, id, "job result could not be saved");
        }
        lock(&self.running).remove(&id);
    }

    async fn attempt(&self, job: &mut Job, stop: &CancellationToken, watch: &Watch) -> Result<Outcome> {
        // A dead server must not keep a paused or cancelled job hanging.
        let both = async { Ok::<_, AppError>((self.connect(job.row.src_site).await?, self.connect(job.row.dst_site).await?)) };
        let (src, dst) = tokio::select! {
            biased;
            () = stop.cancelled() => return Ok(Outcome::Stopped),
            r = both => r?,
        };
        match job.row.kind.as_str() {
            "dir" => self.expand(job, &*src, &*dst, stop).await,
            // Sync lists files itself, so it only needs the folder.
            "mkdir" => {
                self.make_folder(job, &*dst).await?;
                Ok(Outcome::Done { bytes: 0 })
            }
            "delete" => delete_checked(&*dst, job, stop, self.logbook.get()).await,
            _ => {
                let s = *lock(&self.settings);
                let options = Options { keep_times: s.keep_times, verify_content: s.verify_content };
                let t = Transfer { src: &*src, dst: &*dst, options, limiter: &self.limiter, stop, observer: watch };
                let out = t.run(&mut job.detail.file).await?;
                if let (Outcome::Done { bytes }, Some(l)) = (&out, self.logbook.get()) {
                    let f = &job.detail.file;
                    // The file has arrived; not being able to look at it is no reason to send it again.
                    let there = dst.stat(&f.dst_path).await.ok().flatten().map(|e| e.fingerprint());
                    let there = there.unwrap_or(Fingerprint { size: *bytes, mtime: None, etag: None });
                    l.done(&owner(job.row.id), Some(there), f.source.clone(), f.sha.as_deref())?;
                }
                Ok(out)
            }
        }
    }

    async fn make_folder(&self, job: &Job, dst: &dyn Remote) -> Result<()> {
        let p = &job.detail.file.dst_path;
        let Some(l) = self.logbook.get() else { return mkdir_all(dst, p).await };
        let id = owner(job.row.id);
        if dst.stat(p).await?.is_none() {
            l.before_mkdir(&job.row.batch, &id, p)?;
            mkdir_all(dst, p).await?;
        }
        l.done(&id, None, None, None)?;
        Ok(())
    }

    /// Create the folder and queue what is in it. The children and the finished
    /// mark are saved together, so a crash can neither lose nor double them.
    async fn expand(&self, job: &Job, src: &dyn Remote, dst: &dyn Remote, stop: &CancellationToken) -> Result<Outcome> {
        let f = &job.detail.file;
        self.make_folder(job, dst).await?;
        let mut entries = src.list(&f.src_path).await?;
        if stop.is_cancelled() {
            return Ok(Outcome::Stopped);
        }
        // Links to folders are left out: following them can loop forever.
        entries.retain(|e| !path::is_ours(&e.name) && matches!(e.kind, EntryKind::File | EntryKind::Dir) || (e.kind == EntryKind::Symlink && !e.link_dir && e.size.is_some()));
        entries.sort_by(|a, b| a.is_dir_like().cmp(&b.is_dir_like()).then_with(|| a.name.cmp(&b.name)));
        let names = if job.row.dst_site == LOCAL { local_names(&entries) } else { entries.iter().map(|e| e.name.clone()).collect() };
        let items: Vec<Item> = entries
            .iter()
            .zip(names)
            .map(|(e, n)| Item { storage_class: f.storage_class.clone(), ..Item::copy(e, path::join(&f.dst_path, &n), f.rule) })
            .collect();
        self.db.with(|c| {
            let tx = c.transaction()?;
            let prio: i64 = tx.query_row("SELECT prio FROM jobs WHERE id = ?1", [job.row.id], |r| r.get(0))?;
            insert(&tx, &job.row.batch, job.row.src_site, job.row.dst_site, prio, &items)?;
            tx.execute("UPDATE jobs SET state = 'done' WHERE id = ?1", [job.row.id])?;
            tx.commit()?;
            Ok(())
        })?;
        Ok(Outcome::Done { bytes: 0 })
    }

    pub fn add(&self, src: i64, dst: i64, items: &[Item]) -> Result<String> {
        self.add_as(src, dst, items, &Voyage::new("copy"))
    }

    pub fn add_as(&self, src: i64, dst: i64, items: &[Item], voyage: &Voyage) -> Result<String> {
        for i in items {
            if src == dst && i.kind != "delete" {
                if i.src_path == i.dst_path {
                    return Err(AppError::invalid("The source and the destination are the same."));
                }
                if i.kind == "dir" && path::is_inside(&i.src_path, &i.dst_path) {
                    return Err(AppError::invalid("A folder cannot be copied into itself."));
                }
            }
        }
        let batch = uuid::Uuid::new_v4().to_string();
        self.db.with(|c| {
            let tx = c.transaction()?;
            insert(&tx, &batch, src, dst, 0, items)?;
            if let Some(l) = self.logbook.get() {
                l.open(&tx, &batch, dst, voyage)?;
            }
            if let Some(d) = &voyage.delivery {
                // Where nothing can wait out of sight, pages go last, so they
                // never point to files that are not there yet.
                tx.execute(
                    &format!(
                        "UPDATE jobs SET detail = json_set(detail, '$.file.prove', json('true'), '$.file.together', json(?2)),
                         state = CASE WHEN ?3 AND {PAGE} THEN 'ready' ELSE state END
                         WHERE batch = ?1 AND kind = 'file'"
                    ),
                    params![batch, d.stages.to_string(), !d.stages],
                )?;
            }
            tx.commit()?;
            Ok(())
        })?;
        self.change();
        Ok(batch)
    }

    pub fn page(&self, filter: &str, offset: u32, limit: u32) -> Result<Vec<JobRow>> {
        let clause = match filter {
            "active" => "state IN ('running', 'queued', 'paused', 'conflict', 'ready')",
            "problems" => "state IN ('failed', 'conflict')",
            "finished" => "state IN ('done', 'skipped', 'cancelled')",
            _ => "1",
        };
        let order = if filter == "finished" { "finished DESC, id DESC" } else {
            "CASE state WHEN 'running' THEN 0 WHEN 'conflict' THEN 1 WHEN 'failed' THEN 2 WHEN 'queued' THEN 3 WHEN 'paused' THEN 4 ELSE 5 END, prio, id"
        };
        let mut rows = self.db.with(|c| {
            let mut q = c.prepare_cached(&format!("SELECT {COLS} FROM jobs WHERE {clause} ORDER BY {order} LIMIT ?1 OFFSET ?2"))?;
            let rows = q.query_map(params![limit.min(1000), offset], |r| Ok(read(r)?.row))?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })?;
        let running = lock(&self.running);
        for r in &mut rows {
            if let Some(a) = running.get(&r.id) {
                r.done = a.done.load(Ordering::Relaxed);
                r.size = a.size.load(Ordering::Relaxed).max(r.size);
            }
        }
        Ok(rows)
    }

    pub fn counts(&self) -> Result<Counts> {
        self.db.with(|c| {
            let mut q = c.prepare_cached("SELECT state, count(*), coalesce(sum(max(size - done, 0)), 0) FROM jobs GROUP BY state")?;
            let mut out = Counts::default();
            let mut rows = q.query([])?;
            while let Some(r) = rows.next()? {
                let (state, n, left): (String, u64, u64) = (r.get(0)?, r.get(1)?, r.get(2)?);
                let open = match state.as_str() {
                    "queued" => (&mut out.queued, true),
                    "running" => (&mut out.running, true),
                    "paused" => (&mut out.paused, true),
                    "conflict" => (&mut out.conflict, false),
                    "failed" => (&mut out.failed, false),
                    "done" => (&mut out.done, false),
                    "skipped" => (&mut out.skipped, false),
                    "ready" => (&mut out.ready, false),
                    _ => (&mut out.cancelled, false),
                };
                *open.0 = n;
                if open.1 {
                    out.bytes_left += left;
                }
            }
            Ok(out)
        })
    }

    pub fn tick(&self) -> Result<Tick> {
        let changed = self.dirty.swap(false, Ordering::AcqRel);
        let now = Instant::now();
        let mut unsaved = 0;
        let active: Vec<Active> = {
            let mut running = lock(&self.running);
            let mut all: Vec<_> = running
                .values_mut()
                .map(|r| {
                    let done = r.done.load(Ordering::Relaxed);
                    r.samples.push((now, done));
                    r.samples.retain(|(t, _)| now.duration_since(*t) < Duration::from_secs(3));
                    let (t0, d0) = r.samples[0];
                    let secs = now.duration_since(t0).as_secs_f64();
                    let rate = if secs > 0.3 { (done.saturating_sub(d0) as f64 / secs) as u64 } else { 0 };
                    unsaved += done.saturating_sub(r.row.done);
                    Active {
                        id: r.row.id,
                        name: r.row.name.clone(),
                        kind: r.row.kind.clone(),
                        src_site: r.row.src_site,
                        dst_site: r.row.dst_site,
                        src_path: r.row.src_path.clone(),
                        dst_path: r.row.dst_path.clone(),
                        size: r.size.load(Ordering::Relaxed),
                        done,
                        rate,
                    }
                })
                .collect();
            all.sort_by_key(|a| a.id);
            all
        };
        let _ = unsaved;
        Ok(Tick {
            rate: active.iter().map(|a| a.rate).sum(),
            moored: if active.is_empty() { self.moored()? } else { Vec::new() },
            active,
            counts: self.counts()?,
            held: self.is_held(),
            changed,
            touched: lock(&self.touched).drain().collect(),
            retrying: self.retrying()?,
            delivery: self.delivery()?,
            blocked: lock(&self.blocked).iter().map(|(s, e)| Blocked { site: *s, error: e.clone() }).collect(),
        })
    }

    fn moored(&self) -> Result<Vec<Active>> {
        self.db.with(|c| {
            let mut q = c.prepare_cached(&format!(
                "SELECT {COLS} FROM jobs WHERE state IN ('queued', 'paused') AND done > 0 ORDER BY prio, id LIMIT 3"
            ))?;
            let rows = q.query_map([], |r| {
                let r = read(r)?.row;
                Ok(Active {
                    id: r.id,
                    name: r.name,
                    kind: r.kind,
                    src_site: r.src_site,
                    dst_site: r.dst_site,
                    src_path: r.src_path,
                    dst_path: r.dst_path,
                    size: r.size,
                    done: r.done,
                    rate: 0,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
        })
    }

    fn retrying(&self) -> Result<Option<Retrying>> {
        let now = now_ms();
        self.db.with(|c| {
            let (count, next, message) = c.query_row(
                "SELECT count(*), min(not_before), max(message) FROM jobs WHERE state = 'queued' AND not_before > ?1",
                [now],
                |r| Ok((r.get::<_, u64>(0)?, r.get::<_, Option<i64>>(1)?, r.get::<_, Option<String>>(2)?)),
            )?;
            Ok(next.map(|n| Retrying { count, in_ms: n - now, message: message.unwrap_or_default() }))
        })
    }

    /// Do not wait for the next try.
    pub fn try_now(&self) -> Result<()> {
        self.db.with(|c| Ok(c.execute("UPDATE jobs SET not_before = 0 WHERE state = 'queued'", [])?))?;
        self.change();
        Ok(())
    }

    /// Hold back everything, or let it go on.
    pub fn hold(&self, held: bool) {
        self.held.store(held, Ordering::Release);
        if held {
            for r in lock(&self.running).values() {
                r.stop.cancel();
            }
        }
        self.change();
    }

    /// The user signed in or accepted a key; let the jobs of that site go on.
    pub fn unblock(&self, site: i64) {
        lock(&self.blocked).remove(&site);
        self.change();
    }

    fn set_state(&self, ids: &[i64], from: &str, to: &str) -> Result<()> {
        let ids = serde_json::to_string(ids)?;
        let from = serde_json::to_string(&from.split(' ').collect::<Vec<_>>())?;
        self.db.with(|c| {
            c.execute(
                "UPDATE jobs SET state = ?1, not_before = 0, finished = NULL,
                 message = CASE WHEN ?1 = 'queued' THEN NULL ELSE message END,
                 attempts = CASE WHEN ?1 = 'queued' THEN 0 ELSE attempts END
                 WHERE id IN (SELECT value FROM json_each(?2)) AND state IN (SELECT value FROM json_each(?3))",
                params![to, ids, from],
            )?;
            Ok(())
        })?;
        self.change();
        Ok(())
    }

    fn stop(&self, ids: &[i64], then: &'static str) {
        let running = lock(&self.running);
        for r in ids.iter().filter_map(|i| running.get(i)) {
            *lock(&r.then) = then;
            r.stop.cancel();
        }
    }

    pub fn pause(&self, ids: &[i64]) -> Result<()> {
        self.stop(ids, "paused");
        self.set_state(ids, "queued", "paused")
    }

    pub fn resume(&self, ids: &[i64]) -> Result<()> {
        let list = serde_json::to_string(ids)?;
        self.db.with(|c| {
            // Sending files of a delivery that was called off starts it again.
            c.execute(
                "UPDATE trips SET stage = 'loading' WHERE stage = 'off' AND id IN (SELECT batch FROM jobs WHERE id IN (SELECT value FROM json_each(?1)))",
                [list],
            )?;
            Ok(())
        })?;
        self.set_state(ids, "paused failed cancelled", "queued")
    }

    pub fn move_to_top(&self, ids: &[i64]) -> Result<()> {
        let ids = serde_json::to_string(ids)?;
        self.db.with(|c| {
            c.execute(
                "UPDATE jobs SET prio = (SELECT min(prio) FROM jobs) - 1 WHERE id IN (SELECT value FROM json_each(?1))",
                [ids],
            )?;
            Ok(())
        })?;
        self.change();
        Ok(())
    }

    /// Stop these jobs and remove what they have written so far.
    pub async fn cancel(&self, ids: &[i64]) -> Result<()> {
        // Part of a delivery would be a broken site, so all of it is called off.
        let list = serde_json::to_string(ids)?;
        let (all, off): (Vec<i64>, Vec<String>) = self.db.with(|c| {
            let off = {
                let mut q = c.prepare("SELECT id FROM trips WHERE stage = 'loading' AND id IN (SELECT batch FROM jobs WHERE id IN (SELECT value FROM json_each(?1)))")?;
                q.query_map([&list], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?
            };
            let mut q = c.prepare("SELECT id FROM jobs WHERE batch IN (SELECT value FROM json_each(?1)) OR id IN (SELECT value FROM json_each(?2))")?;
            let all = q.query_map([serde_json::to_string(&off)?, list], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
            for t in &off {
                c.execute("UPDATE trips SET stage = 'off' WHERE id = ?1", [t])?;
            }
            Ok((all, off))
        })?;
        let ids = &all[..];
        self.stop(ids, "cancelled");
        let list = serde_json::to_string(ids)?;
        let partial: Vec<Job> = self.db.with(|c| {
            let mut q = c.prepare(&format!(
                "SELECT {COLS} FROM jobs WHERE id IN (SELECT value FROM json_each(?1)) AND kind = 'file'
                 AND state IN ('queued', 'paused', 'failed', 'conflict', 'ready')"
            ))?;
            let rows = q.query_map([list], read)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })?;
        self.set_state(ids, "queued paused failed conflict ready", "cancelled")?;
        if let Some(l) = self.logbook.get() {
            for id in ids {
                if !lock(&self.running).contains_key(id) {
                    l.forget(&owner(*id))?;
                }
            }
        }
        for j in partial.iter().filter(|j| j.detail.file.begun || j.detail.file.checkpoint != Default::default()) {
            // Best effort: the server may be out of reach right now.
            if let Ok(Ok(dst)) = tokio::time::timeout(Duration::from_secs(10), self.hub.get(j.row.dst_site)).await {
                let _ = engine::cleanup(&*dst, &j.detail.file).await;
            }
        }
        for t in off {
            if let Err(e) = self.tidy_up(&t, ids).await {
                tracing::warn!(error = %e.message, "folders of a delivery were left behind");
            }
        }
        Ok(())
    }

    /// Remove the folders a delivery made before it was called off.
    async fn tidy_up(&self, trip: &str, ids: &[i64]) -> Result<()> {
        for _ in 0..500 {
            if !ids.iter().any(|i| lock(&self.running).contains_key(i)) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let Some(l) = self.logbook.get() else { return Ok(()) };
        let mut made: Vec<String> = l.changes(trip)?.into_iter().filter(|c| c.what == super::logbook::What::Mkdir).map(|c| c.path).collect();
        made.sort_by_key(|p| std::cmp::Reverse(p.len()));
        let dst = self.hub.get(l.site_of(trip)?).await?;
        for p in made {
            if dst.list(&p).await.is_ok_and(|x| x.is_empty()) && dst.remove_dir(&p).await.is_ok() {
                self.db.with(|c| Ok(c.execute("DELETE FROM changes WHERE trip = ?1 AND path = ?2 AND what = 'mkdir'", [trip, &p])?))?;
            }
        }
        Ok(())
    }

    fn delivery(&self) -> Result<Option<Delivering>> {
        self.db.with(|c| {
            let mut q = c.prepare_cached(
                "SELECT t.id, t.site, (SELECT name FROM routes WHERE id = t.route), t.stage, count(j.id), coalesce(sum(j.state = 'ready'), 0),
                        coalesce(sum(j.state = 'done'), 0), coalesce(sum(j.state IN ('failed', 'conflict')), 0),
                        (SELECT count(sha) FROM changes WHERE trip = t.id AND state = 'done'), t.web, t.look_before, t.look_after,
                        EXISTS (SELECT 1 FROM trips u WHERE u.undoes = t.id), t.kind
                 FROM (SELECT * FROM trips ORDER BY coalesce(stage IN ('loading', 'switching'), 0) DESC, created DESC, rowid DESC LIMIT 1) t
                 LEFT JOIN jobs j ON j.batch = t.id AND j.kind = 'file' WHERE t.stage IS NOT NULL GROUP BY t.id",
            )?;
            let row = q.query_row([], |r| {
                Ok(Delivering {
                    trip: r.get(0)?,
                    site: r.get(1)?,
                    route: r.get(2)?,
                    stage: r.get(3)?,
                    files: r.get(4)?,
                    aboard: r.get(5)?,
                    live: r.get(6)?,
                    trouble: r.get(7)?,
                    proven: r.get(8)?,
                    web: r.get(9)?,
                    before: r.get::<_, Option<String>>(10)?.and_then(|s| serde_json::from_str(&s).ok()),
                    after: r.get::<_, Option<String>>(11)?.and_then(|s| serde_json::from_str(&s).ok()),
                    undone: r.get(12)?,
                    kind: r.get(13)?,
                })
            });
            Ok(row.optional()?)
        })
    }

    fn advance_all(self: Arc<Self>) -> Result<()> {
        let held = self.is_held();
        let open: Vec<(String, String)> = self.db.with(|c| {
            let mut q = c.prepare_cached("SELECT id, stage FROM trips WHERE stage = 'switching' OR (stage = 'loading' AND NOT ?1)")?;
            Ok(q.query_map([held], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?)
        })?;
        for (trip, stage) in open {
            let now = Instant::now();
            {
                let mut m = lock(&self.moving);
                if m.get(&trip).is_some_and(|t| *t > now) {
                    continue;
                }
                m.insert(trip.clone(), now + Duration::from_secs(3600));
            }
            let me = self.clone();
            tokio::spawn(async move {
                let wait = match me.advance(&trip, &stage).await {
                    Ok(true) => Duration::ZERO,
                    Ok(false) => Duration::from_millis(200),
                    Err(e) => {
                        tracing::warn!(error = %e.message, "a delivery waits");
                        Duration::from_secs(3)
                    }
                };
                lock(&me.moving).insert(trip, Instant::now() + wait);
                if wait.is_zero() {
                    me.change();
                }
            });
        }
        Ok(())
    }

    /// Move a delivery on if it can. True when something changed.
    async fn advance(&self, trip: &str, stage: &str) -> Result<bool> {
        let open: u64 = self.db.with(|c| {
            let q = if stage == "loading" {
                "SELECT count(*) FROM jobs WHERE batch = ?1 AND kind <> 'delete' AND state NOT IN ('ready', 'done', 'skipped')"
            } else {
                "SELECT count(*) FROM jobs WHERE batch = ?1 AND state NOT IN ('done', 'skipped', 'cancelled')"
            };
            Ok(c.query_row(q, [trip], |r| r.get(0))?)
        })?;
        if open > 0 {
            return Ok(false);
        }
        if stage == "switching" {
            let web: Option<String> = self.db.with(|c| Ok(c.query_row("SELECT web FROM trips WHERE id = ?1", [trip], |r| r.get(0))?))?;
            let look = match web {
                Some(w) => Some(serde_json::to_string(&sitecheck::look(&w).await)?),
                None => None,
            };
            self.db.with(|c| Ok(c.execute("UPDATE trips SET stage = 'done', look_after = ?2, finished = ?3 WHERE id = ?1", params![trip, look, now_ms()])?))?;
            return Ok(true);
        }
        // Everything is there. Before anything becomes visible, make sure that
        // nobody touched the files it replaces in the meantime.
        let ready: Vec<Job> = self.db.with(|c| {
            let mut q = c.prepare(&format!("SELECT {COLS} FROM jobs WHERE batch = ?1 AND state = 'ready'"))?;
            Ok(q.query_map([trip], read)?.collect::<rusqlite::Result<_>>()?)
        })?;
        let mut moved = vec![];
        if let Some(first) = ready.first() {
            let dst = self.connect(first.row.dst_site).await?;
            let mut looks = futures::stream::iter(ready)
                .map(|j| {
                    let dst = dst.clone();
                    async move {
                        let now = dst.stat(&j.detail.file.dst_path).await;
                        (j, now)
                    }
                })
                .buffer_unordered(dst.caps().max_parallel.clamp(1, 8));
            while let Some((j, now)) = looks.next().await {
                let now = now.inspect_err(|e| {
                    if e.is_connection() {
                        self.hub.drop_site(j.row.dst_site);
                    }
                })?;
                let still = match (&j.detail.file.target, &now) {
                    (Target::Absent, None) => true,
                    (Target::Present(f), Some(e)) => f.matches(&e.fingerprint()),
                    (Target::Unknown, _) => true,
                    _ => false,
                };
                if !still {
                    moved.push((j.row.id, now, j.detail.clone()));
                }
            }
        }
        if !moved.iter().any(|m: &(i64, Option<Entry>, Detail)| m.1.is_some()) {
            // The page as visitors see it until now.
            let web: Option<String> = self.db.with(|c| Ok(c.query_row("SELECT web FROM trips WHERE id = ?1 AND look_before IS NULL", [trip], |r| r.get(0)).optional()?.flatten()))?;
            if let Some(w) = web {
                let look = serde_json::to_string(&sitecheck::look(&w).await)?;
                self.db.with(|c| Ok(c.execute("UPDATE trips SET look_before = ?2 WHERE id = ?1", [trip, &look])?))?;
            }
        }
        self.db.with(|c| {
            let tx = c.transaction()?;
            for (id, now, mut d) in moved.clone() {
                if let Some(target) = now {
                    let f = d.file.source.clone().unwrap_or(Fingerprint { size: 0, mtime: None, etag: None });
                    let source = Entry { size: Some(f.size), mtime: f.mtime, ..Entry::new(&d.file.src_path, EntryKind::File) };
                    d.conflict = Some(Conflict { source, target });
                    tx.execute(
                        "UPDATE jobs SET state = 'conflict', message = 'Somebody changed this file while the delivery was loading.', detail = ?2 WHERE id = ?1",
                        params![id, serde_json::to_string(&d)?],
                    )?;
                } else {
                    // Gone on the server: nothing is overwritten any more.
                    d.file.target = Target::Absent;
                    tx.execute("UPDATE jobs SET detail = ?2 WHERE id = ?1", params![id, serde_json::to_string(&d)?])?;
                }
            }
            if !moved.iter().any(|m| m.1.is_some()) {
                // A call-off that came in meanwhile wins.
                let go = tx.execute("UPDATE trips SET stage = 'switching' WHERE id = ?1 AND stage = 'loading'", [trip])?;
                if go > 0 {
                    // First what pages need, then the pages, before any other work.
                    tx.execute(
                        &format!(
                            "UPDATE jobs SET state = 'queued', detail = json_set(detail, '$.file.go', json('true')),
                             prio = (SELECT min(prio) FROM jobs) - CASE WHEN {PAGE} THEN 1 ELSE 2 END WHERE batch = ?1 AND state = 'ready'"
                        ),
                        [trip],
                    )?;
                }
            }
            tx.commit()?;
            Ok(())
        })?;
        Ok(true)
    }

    /// Answer a conflict. `rule` replaces the job's rule; with `all`, also for
    /// every other open conflict and waiting job of the same batch.
    pub fn decide(&self, id: i64, rule: ConflictRule, all: bool) -> Result<()> {
        self.db.with(|c| {
            let tx = c.transaction()?;
            let jobs: Vec<Job> = {
                let mut q = tx.prepare(&format!(
                    "SELECT {COLS} FROM jobs WHERE (id = ?1 AND state = 'conflict') OR
                     (?2 AND batch = (SELECT batch FROM jobs WHERE id = ?1) AND state IN ('conflict', 'queued', 'paused'))"
                ))?;
                q.query_map(params![id, all], read)?.collect::<rusqlite::Result<_>>()?
            };
            for mut j in jobs {
                j.detail.file.rule = rule;
                if let Some(c) = j.detail.conflict.take()
                    && rule == ConflictRule::Overwrite
                {
                    // Permission covers the file the user was shown, not a later one.
                    j.detail.file.target = Target::Present(c.target.fingerprint());
                }
                let state = if j.row.state == "conflict" { "queued" } else { j.row.state.as_str() };
                tx.execute(
                    "UPDATE jobs SET detail = ?2, state = ?3, message = NULL WHERE id = ?1",
                    params![j.row.id, serde_json::to_string(&j.detail)?, state],
                )?;
            }
            tx.commit()?;
            Ok(())
        })?;
        self.change();
        Ok(())
    }

    pub fn clear_finished(&self) -> Result<()> {
        self.db.with(|c| {
            // Keep rows that waiting deletions still look at.
            c.execute(
                "DELETE FROM jobs WHERE state IN ('done', 'skipped', 'cancelled') AND NOT (state = 'cancelled' AND EXISTS
                 (SELECT 1 FROM jobs o WHERE o.batch = jobs.batch AND o.kind = 'delete' AND o.state NOT IN ('done', 'skipped', 'cancelled')))",
                [],
            )?;
            Ok(())
        })?;
        self.change();
        Ok(())
    }

    pub fn ids(&self, states: &[String]) -> Result<Vec<i64>> {
        let states = serde_json::to_string(states)?;
        self.db.with(|c| {
            let mut q = c.prepare("SELECT id FROM jobs WHERE state IN (SELECT value FROM json_each(?1))")?;
            let rows = q.query_map([states], |r| r.get(0))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Stop everything and wait until the positions are saved.
    pub async fn close(&self, patience: Duration) {
        self.closing.store(true, Ordering::Release);
        for r in lock(&self.running).values() {
            r.stop.cancel();
        }
        self.wake.notify_one();
        let end = Instant::now() + patience;
        while self.in_flight.load(Ordering::Acquire) > 0 && Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
}

/// Delete one file or empty folder, but only if it is still what the preview showed.
async fn delete_checked(dst: &dyn Remote, row: &Job, stop: &CancellationToken, log: Option<&Arc<Logbook>>) -> Result<Outcome> {
    let (job, id) = (&row.detail.file, owner(row.row.id));
    let noted = |id: &str| log.map_or(Ok(false), |l| l.done(id, None, None, None));
    if stop.is_cancelled() {
        return Ok(Outcome::Stopped);
    }
    let Some(now) = dst.stat(&job.dst_path).await? else {
        // Gone because we removed it just before the line was lost.
        if noted(&id)? {
            return Ok(Outcome::Done { bytes: 0 });
        }
        return Ok(Outcome::Skipped { reason: "It was already gone." });
    };
    if now.kind == EntryKind::Dir {
        if !dst.list(&job.dst_path).await?.is_empty() {
            return Ok(Outcome::Skipped { reason: "The folder is not empty any more, so it was kept." });
        }
        if let Some(l) = log {
            l.before_delete(&row.row.batch, &id, dst, &now, stop).await?;
        }
        dst.remove_dir(&job.dst_path).await?;
        noted(&id)?;
        return Ok(Outcome::Done { bytes: 0 });
    }
    match &job.target {
        Target::Present(f) if f.matches(&now.fingerprint()) => {
            if let Some(l) = log {
                l.before_delete(&row.row.batch, &id, dst, &now, stop).await?;
                // Keeping a large file takes a while.
                if !dst.stat(&job.dst_path).await?.is_some_and(|e| f.matches(&e.fingerprint())) {
                    return Ok(Outcome::Skipped { reason: "The file changed after the preview, so it was kept." });
                }
            }
            dst.remove_file(&job.dst_path).await?;
            noted(&id)?;
            Ok(Outcome::Done { bytes: 0 })
        }
        _ => Ok(Outcome::Skipped { reason: "The file changed after the preview, so it was kept." }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_that_collide_on_this_system_are_told_apart() {
        let e = |n: &str| Entry::new(&format!("/{n}"), EntryKind::File);
        let names = local_names(&[e("README"), e("readme"), e("a:b"), e("a_b")]);
        if cfg!(windows) {
            assert_eq!(names, ["README", "readme (2)", "a_b", "a_b (2)"]);
        } else if cfg!(target_os = "macos") {
            assert_eq!(names, ["README", "readme (2)", "a:b", "a_b"]);
        } else {
            assert_eq!(names, ["README", "readme", "a:b", "a_b"]);
        }
    }
}
