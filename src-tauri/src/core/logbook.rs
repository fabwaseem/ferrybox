// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! What Ferrybox changed, and the old versions needed to put it back.
//!
//! Before a file is replaced or deleted its old content is copied to this PC.
//! An undo is an ordinary set of transfers, so it survives a lost line, asks
//! before it touches a file that changed since, and can itself be undone.

use super::engine::{ConflictRule, FileJob, Target};
use super::queue::Item;
use super::remote::local::{LocalRemote, from_native, native};
use super::remote::{Entry, EntryKind, Fingerprint, Remote, path};
use super::sitecheck::Look;
use super::sites::LOCAL;
use super::sync;
use crate::db::{Db, now_ms};
use crate::error::{AppError, ErrorKind, Result};
use futures::StreamExt;
use rusqlite::{OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, PoisonError};
use tokio::io::AsyncWriteExt;
use tokio_util::sync::CancellationToken;

pub const DAY: i64 = 86_400_000;
/// Old versions together never take more than this.
const MOST: u64 = 5 * 1024 * 1024 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct Rules {
    pub keep: bool,
    pub days: i64,
    /// Larger files are changed without keeping the old version.
    pub largest: u64,
}

/// One set of changes, as the user made it.
#[derive(Debug, Clone)]
pub struct Voyage {
    /// `copy`, `sync`, `edit`, `delete` or `undo`
    pub kind: &'static str,
    pub route: Option<Leg>,
    pub undoes: Option<String>,
    pub delivery: Option<Delivery>,
}

/// A set of files that goes live together.
#[derive(Debug, Clone, Default)]
pub struct Delivery {
    /// The server can hold finished files out of sight.
    pub stages: bool,
    pub note: Option<String>,
    /// A page to look at before and after.
    pub web: Option<String>,
}

impl Voyage {
    pub fn new(kind: &'static str) -> Self {
        Self { kind, route: None, undoes: None, delivery: None }
    }
}

/// Which way a saved route is travelled, to remember what it left behind.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Leg {
    pub route: i64,
    pub to_right: bool,
    pub src_root: String,
    pub dst_root: String,
    pub windows: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum What {
    Add,
    Replace,
    Delete,
    Mkdir,
    Rmdir,
}

impl What {
    fn text(self) -> &'static str {
        match self {
            Self::Add => "add",
            Self::Replace => "replace",
            Self::Delete => "delete",
            Self::Mkdir => "mkdir",
            Self::Rmdir => "rmdir",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "replace" => Self::Replace,
            "delete" => Self::Delete,
            "mkdir" => Self::Mkdir,
            "rmdir" => Self::Rmdir,
            _ => Self::Add,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Trip {
    pub id: String,
    pub site: i64,
    pub kind: String,
    pub route: Option<String>,
    pub undoes: Option<String>,
    /// An undo of this trip has changed something.
    pub undone: bool,
    pub created: i64,
    pub expires: i64,
    pub added: u64,
    pub replaced: u64,
    pub deleted: u64,
    pub folders: u64,
    /// Replaced or deleted without an old version.
    pub not_kept: u64,
    /// One of the paths, to recognise it by.
    pub sample: String,
    /// For deliveries: `loading`, `switching`, `done` or `off`
    pub stage: Option<String>,
    pub note: Option<String>,
    pub web: Option<String>,
    pub before: Option<Look>,
    pub after: Option<Look>,
    pub finished: Option<i64>,
    /// Files that were read back and compared.
    pub proven: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub id: i64,
    pub path: String,
    pub what: What,
    pub size: Option<u64>,
    /// The old version is on this PC.
    pub kept: bool,
    pub why: Option<String>,
    /// SHA-256 of what was delivered.
    pub sha: Option<String>,
    /// Size of what was delivered.
    pub new_size: Option<u64>,
    #[serde(skip)]
    file: Option<String>,
    #[serde(skip)]
    mode: Option<u32>,
    #[serde(skip)]
    after: Option<Fingerprint>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Standing {
    /// Still as this trip left it.
    Ready,
    /// Somebody, or a later trip, changed it since.
    Changed,
    /// Already as it was before.
    Already,
    /// There is no old version to put back.
    NotKept,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoRow {
    #[serde(flatten)]
    pub change: Change,
    pub standing: Standing,
    #[serde(skip)]
    now: Option<Entry>,
}

pub struct Logbook {
    db: Db,
    dir: PathBuf,
    rules: Mutex<Rules>,
}

fn json<T: Serialize>(v: &T) -> Result<String> {
    Ok(serde_json::to_string(v)?)
}

impl Logbook {
    pub fn new(db: Db, dir: PathBuf, rules: Rules) -> Result<Arc<Self>> {
        std::fs::create_dir_all(&dir)?;
        Ok(Arc::new(Self { db, dir, rules: Mutex::new(rules) }))
    }

    pub fn configure(&self, rules: Rules) {
        *self.rules.lock().unwrap_or_else(PoisonError::into_inner) = rules;
    }
    fn rules(&self) -> Rules {
        *self.rules.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Saved together with the jobs, so neither exists without the other.
    pub fn open(&self, tx: &Transaction<'_>, trip: &str, site: i64, v: &Voyage) -> Result<()> {
        let now = now_ms();
        let leg = v.route.as_ref().map(json).transpose()?;
        let d = v.delivery.as_ref();
        tx.execute(
            "INSERT OR IGNORE INTO trips (id, site, kind, route, leg, undoes, created, expires, stage, note, web)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
            params![
                trip,
                site,
                v.kind,
                v.route.as_ref().map(|l| l.route),
                leg,
                v.undoes,
                now,
                now + self.rules().days * DAY,
                d.map(|_| "loading"),
                d.and_then(|d| d.note.as_ref()),
                d.and_then(|d| d.web.as_ref())
            ],
        )?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn put(&self, trip: &str, owner: &str, p: &str, what: What, before: Option<&Entry>, file: Option<(String, u64)>, why: Option<String>) -> Result<()> {
        let print = before.map(|e| json(&e.fingerprint())).transpose()?;
        self.db.with(|c| {
            c.execute(
                "INSERT OR REPLACE INTO changes (owner, trip, path, what, state, before, mode, file, bytes, why, at)
                 VALUES (?1, ?2, ?3, ?4, 'pending', ?5, ?6, ?7, ?8, ?9, ?10)",
                params![owner, trip, p, what.text(), print, before.and_then(|e| e.mode), file.as_ref().map(|f| &f.0), file.as_ref().map_or(0, |f| f.1), why, now_ms()],
            )?;
            Ok(())
        })
    }

    fn pending(&self, owner: &str) -> Result<bool> {
        self.db.with(|c| Ok(c.query_row("SELECT 1 FROM changes WHERE owner = ?1 AND state = 'pending'", [owner], |_| Ok(())).optional()?.is_some()))
    }

    /// Called right before a file is put in place. `job.target` is what is there now.
    pub async fn before_write(&self, trip: &str, owner: &str, dst: &dyn Remote, job: &FileJob, stop: &CancellationToken) -> Result<()> {
        // After an interrupted finish the file there may already be the new one,
        // so the version kept the first time is the right one.
        if job.recommit && self.pending(owner)? {
            return Ok(());
        }
        match &job.target {
            Target::Present(_) => match dst.stat(&job.dst_path).await? {
                Some(e) => self.keep(trip, owner, dst, &e, What::Replace, stop).await,
                None => self.put(trip, owner, &job.dst_path, What::Add, None, None, None),
            },
            _ => self.put(trip, owner, &job.dst_path, What::Add, None, None, None),
        }
    }

    pub fn before_mkdir(&self, trip: &str, owner: &str, p: &str) -> Result<()> {
        self.put(trip, owner, p, What::Mkdir, None, None, None)
    }

    pub async fn before_delete(&self, trip: &str, owner: &str, dst: &dyn Remote, e: &Entry, stop: &CancellationToken) -> Result<()> {
        if e.kind == EntryKind::Dir {
            return self.put(trip, owner, &e.path, What::Rmdir, Some(e), None, None);
        }
        self.keep(trip, owner, dst, e, What::Delete, stop).await
    }

    async fn keep(&self, trip: &str, owner: &str, dst: &dyn Remote, e: &Entry, what: What, stop: &CancellationToken) -> Result<()> {
        // Kept a moment ago, and still the same file.
        let same = self.db.with(|c| {
            let q = "SELECT before FROM changes WHERE owner = ?1 AND state = 'pending' AND file IS NOT NULL AND path = ?2";
            Ok(c.query_row(q, [owner, &e.path], |r| r.get::<_, Option<String>>(0)).optional()?.flatten())
        })?;
        if same.and_then(|s| serde_json::from_str::<Fingerprint>(&s).ok()).is_some_and(|f| f.matches(&e.fingerprint())) {
            return Ok(());
        }
        self.drop_file(owner)?;
        let r = self.rules();
        let size = e.size.unwrap_or(0);
        let why = if !r.keep {
            Some("Keeping old versions was switched off.".to_string())
        } else if e.kind == EntryKind::Symlink {
            Some("It was a link.".into())
        } else if size > r.largest {
            Some(format!("It was larger than {} MB.", r.largest / 1024 / 1024))
        } else {
            None
        };
        if let Some(why) = why {
            return self.put(trip, owner, &e.path, what, Some(e), None, Some(why));
        }
        let place = format!("{trip}/{}", uuid::Uuid::new_v4().simple());
        match self.fetch(&place, dst, e, stop).await {
            Ok(name) => self.put(trip, owner, &e.path, what, Some(e), Some((format!("{place}/{name}"), size)), None),
            // Without a connection the change itself cannot happen either.
            Err(x) if x.is_connection() || x.is_transient() || x.kind == ErrorKind::Cancelled => {
                let _ = std::fs::remove_dir_all(self.dir.join(&place));
                Err(x)
            }
            Err(x) => {
                let _ = std::fs::remove_dir_all(self.dir.join(&place));
                tracing::warn!(error = %x, "old version not kept");
                self.put(trip, owner, &e.path, what, Some(e), None, Some(format!("It could not be copied: {}", x.message)))
            }
        }
    }

    async fn fetch(&self, place: &str, src: &dyn Remote, e: &Entry, stop: &CancellationToken) -> Result<String> {
        let folder = self.dir.join(place);
        std::fs::create_dir_all(&folder)?;
        let name = path::safe_local_name(&e.name);
        let to = folder.join(&name);
        let mut f = tokio::fs::File::create(&to).await?;
        let mut s = src.read(&e.path, 0, None).await?;
        let mut n = 0u64;
        loop {
            let next = tokio::select! {
                biased;
                () = stop.cancelled() => return Err(AppError::cancelled()),
                x = s.next() => x,
            };
            let Some(b) = next else { break };
            let b = b?;
            n += b.len() as u64;
            f.write_all(&b).await?;
        }
        // On the disk before the only other copy goes away.
        f.sync_all().await?;
        drop(f);
        if e.size.is_some_and(|s| s != n) {
            return Err(AppError::new(ErrorKind::SourceChanged, format!("“{}” changed while its old version was being kept.", e.name)));
        }
        if let Some(t) = e.mtime {
            let _ = LocalRemote.set_mtime(&from_native(&to)?, t).await;
        }
        Ok(name)
    }

    fn drop_file(&self, owner: &str) -> Result<()> {
        let file: Option<String> =
            self.db.with(|c| Ok(c.query_row("SELECT file FROM changes WHERE owner = ?1", [owner], |r| r.get::<_, Option<String>>(0)).optional()?.flatten()))?;
        if let Some(folder) = file.as_deref().and_then(|f| f.rsplit_once('/')).map(|(d, _)| self.dir.join(d)) {
            let _ = std::fs::remove_dir_all(folder);
        }
        Ok(())
    }

    /// The change was not made after all.
    pub fn forget(&self, owner: &str) -> Result<()> {
        if self.pending(owner)? {
            self.drop_file(owner)?;
            self.db.with(|c| Ok(c.execute("DELETE FROM changes WHERE owner = ?1", [owner])?))?;
        }
        Ok(())
    }

    /// The change was made. True if there was one to finish.
    pub fn done(&self, owner: &str, after: Option<Fingerprint>, source: Option<Fingerprint>, sha: Option<&str>) -> Result<bool> {
        self.db.with(|c| {
            let tx = c.transaction()?;
            let row = tx
                .query_row(
                    "UPDATE changes SET state = 'done', after = ?2, sha = ?3 WHERE owner = ?1 AND state = 'pending'
                     RETURNING path, what, (SELECT leg FROM trips WHERE id = changes.trip), (SELECT site FROM trips WHERE id = changes.trip)",
                    params![owner, after.as_ref().map(json).transpose()?, sha],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, i64>(3)?)),
                )
                .optional()?;
            let Some((p, what, leg, site)) = row else { return Ok(false) };
            if let Some(now) = &after {
                note_own_work(&tx, site, &p, now)?;
            }
            if let Some(leg) = leg.and_then(|l| serde_json::from_str::<Leg>(&l).ok())
                && let Some(rel) = path::relative(&leg.dst_root, &p)
            {
                let k = sync::key(rel, leg.windows);
                match What::parse(&what) {
                    What::Delete | What::Rmdir => {
                        tx.execute("DELETE FROM route_files WHERE route = ?1 AND path = ?2", params![leg.route, k])?;
                    }
                    What::Mkdir => {}
                    _ => {
                        let (l, r) = if leg.to_right { (source, after) } else { (after, source) };
                        remember(&tx, leg.route, &k, l.as_ref(), r.as_ref())?;
                    }
                }
            }
            tx.commit()?;
            Ok(true)
        })
    }

    pub fn trips(&self, offset: u32, limit: u32) -> Result<Vec<Trip>> {
        self.select(None, offset, limit)
    }

    /// One trip, also while nothing of it has happened yet.
    pub fn trip(&self, id: &str) -> Result<Trip> {
        self.select(Some(id), 0, 1)?.pop().ok_or_else(|| AppError::new(ErrorKind::NotFound, "This entry is no longer in the logbook."))
    }

    fn select(&self, one: Option<&str>, offset: u32, limit: u32) -> Result<Vec<Trip>> {
        self.db.with(|c| {
            let mut q = c.prepare_cached(
                "SELECT t.id, t.site, t.kind, (SELECT name FROM routes WHERE id = t.route), t.undoes,
                        EXISTS (SELECT 1 FROM trips u JOIN changes x ON x.trip = u.id AND x.state = 'done' WHERE u.undoes = t.id),
                        t.created, t.expires, coalesce(sum(c.what = 'add'), 0), coalesce(sum(c.what = 'replace'), 0), coalesce(sum(c.what = 'delete'), 0),
                        coalesce(sum(c.what IN ('mkdir', 'rmdir')), 0), coalesce(sum(c.what IN ('replace', 'delete') AND c.file IS NULL), 0),
                        min(CASE WHEN c.what IN ('mkdir', 'rmdir') THEN NULL ELSE c.path END), min(c.path),
                        t.stage, t.note, t.web, t.look_before, t.look_after, t.finished, count(c.sha)
                 FROM trips t LEFT JOIN changes c ON c.trip = t.id AND c.state = 'done'
                 WHERE t.id = ?3 OR (?3 IS NULL AND c.trip IS NOT NULL)
                 GROUP BY t.id ORDER BY t.created DESC, t.rowid DESC LIMIT ?2 OFFSET ?1",
            )?;
            let rows = q.query_map(params![offset, limit.min(500), one], |r| {
                Ok(Trip {
                    id: r.get(0)?,
                    site: r.get(1)?,
                    kind: r.get(2)?,
                    route: r.get(3)?,
                    undoes: r.get(4)?,
                    undone: r.get(5)?,
                    created: r.get(6)?,
                    expires: r.get(7)?,
                    added: r.get(8)?,
                    replaced: r.get(9)?,
                    deleted: r.get(10)?,
                    folders: r.get(11)?,
                    not_kept: r.get(12)?,
                    sample: r.get::<_, Option<String>>(13)?.map_or_else(|| r.get::<_, Option<String>>(14).map(Option::unwrap_or_default), Ok)?,
                    stage: r.get(15)?,
                    note: r.get(16)?,
                    web: r.get(17)?,
                    before: r.get::<_, Option<String>>(18)?.and_then(|s| serde_json::from_str(&s).ok()),
                    after: r.get::<_, Option<String>>(19)?.and_then(|s| serde_json::from_str(&s).ok()),
                    finished: r.get(20)?,
                    proven: r.get(21)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn site_of(&self, trip: &str) -> Result<i64> {
        self.db
            .with(|c| Ok(c.query_row("SELECT site FROM trips WHERE id = ?1", [trip], |r| r.get(0)).optional()?))?
            .ok_or_else(|| AppError::new(ErrorKind::NotFound, "This entry is no longer in the logbook."))
    }

    pub fn changes(&self, trip: &str) -> Result<Vec<Change>> {
        self.db.with(|c| {
            let mut q = c.prepare_cached(
                "SELECT rowid, path, what, before, mode, file, why, after, sha FROM changes WHERE trip = ?1 AND state = 'done' ORDER BY path",
            )?;
            let print = |s: Option<String>| s.and_then(|s| serde_json::from_str::<Fingerprint>(&s).ok());
            let rows = q.query_map([trip], |r| {
                let (what, before, after) = (What::parse(&r.get::<_, String>(2)?), print(r.get(3)?), print(r.get(7)?));
                let file: Option<String> = r.get(5)?;
                Ok(Change {
                    id: r.get(0)?,
                    path: r.get(1)?,
                    what,
                    size: before.as_ref().or(after.as_ref()).map(|f| f.size),
                    kept: file.is_some(),
                    why: r.get(6)?,
                    sha: r.get(8)?,
                    new_size: after.as_ref().map(|f| f.size),
                    file,
                    mode: r.get(4)?,
                    after,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Paths that Ferrybox itself changed again after this trip.
    pub fn changed_later(&self, trip: &str) -> Result<HashSet<String>> {
        self.db.with(|c| {
            let mut q = c.prepare(
                "SELECT DISTINCT l.path FROM changes l JOIN trips t ON t.id = l.trip JOIN changes o ON o.trip = ?1 AND o.path = l.path
                 WHERE l.state = 'done' AND t.site = (SELECT site FROM trips WHERE id = ?1) AND l.trip <> ?1 AND l.at > o.at",
            )?;
            Ok(q.query_map([trip], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
        })
    }

    /// Where the old version of a change is, as a path on this PC.
    pub fn kept_file(&self, trip: &str, change: i64) -> Result<(String, String)> {
        let c = self.changes(trip)?.into_iter().find(|c| c.id == change);
        let c = c.ok_or_else(|| AppError::new(ErrorKind::NotFound, "This entry is no longer in the logbook."))?;
        let f = c.file.ok_or_else(|| AppError::new(ErrorKind::NotFound, "There is no old version of this file."))?;
        Ok((from_native(&self.dir.join(f))?, c.path))
    }

    /// Look at the server and say, for each change, what undoing it would mean.
    pub async fn check(&self, trip: &str, remote: &dyn Remote, stop: &CancellationToken) -> Result<Vec<UndoRow>> {
        // Without the old versions only half of it could be put back.
        let past = self.trip(trip)?.expires < now_ms();
        let look = |change: Change| async move {
            if stop.is_cancelled() {
                return Err(AppError::cancelled());
            }
            let now = remote.stat(&change.path).await?;
            let lost = matches!(change.what, What::Replace | What::Delete) && !change.file.as_ref().is_some_and(|f| self.dir.join(f).exists());
            let as_left = match (&change.after, &now) {
                (Some(a), Some(n)) => n.kind != EntryKind::Dir && a.matches(&n.fingerprint()),
                (None, Some(n)) => change.what == What::Mkdir && n.kind == EntryKind::Dir,
                (_, None) => matches!(change.what, What::Delete | What::Rmdir),
            };
            let standing = match (change.what, &now) {
                (What::Add | What::Mkdir, None) => Standing::Already,
                (What::Rmdir, Some(n)) if n.kind == EntryKind::Dir => Standing::Already,
                _ if lost || past => Standing::NotKept,
                _ if as_left => Standing::Ready,
                _ => Standing::Changed,
            };
            Ok(UndoRow { change, standing, now })
        };
        let rows = futures::stream::iter(self.changes(trip)?).map(look).buffered(remote.caps().max_parallel.clamp(1, 8));
        rows.collect::<Vec<_>>().await.into_iter().collect()
    }

    /// The transfers that put things back. `picked` are ids of changes.
    pub fn undo(&self, rows: &[UndoRow], picked: &[i64]) -> Result<Vec<Item>> {
        let (mut folders, mut files, mut gone, mut empty) = (vec![], vec![], vec![], vec![]);
        for r in rows.iter().filter(|r| picked.contains(&r.change.id) && matches!(r.standing, Standing::Ready | Standing::Changed)) {
            let c = &r.change;
            // Permission covers what the user was shown, not something newer.
            let there = Some(r.now.as_ref().map_or(Target::Absent, |e| Target::Present(e.fingerprint())));
            let item = |kind, src_path: String| Item {
                kind,
                src_path,
                dst_path: c.path.clone(),
                size: c.size.unwrap_or(0),
                rule: ConflictRule::Ask,
                expect_source: None,
                expect_target: there.clone(),
                storage_class: None,
                mode: c.mode,
            };
            match (c.what, &c.file) {
                (What::Rmdir, _) => folders.push(item("mkdir", String::new())),
                (What::Replace | What::Delete, Some(f)) => files.push(item("file", from_native(&self.dir.join(f))?)),
                (What::Add, _) => gone.push(item("delete", String::new())),
                (What::Mkdir, _) => empty.push(item("delete", String::new())),
                _ => {}
            }
        }
        // Folders before what goes into them, and removed only once empty.
        empty.reverse();
        folders.append(&mut files);
        folders.append(&mut gone);
        folders.append(&mut empty);
        Ok(folders)
    }

    /// Remove what is past its date, and the oldest versions if they take too much room.
    pub fn tidy(&self, now: i64) -> Result<()> {
        let old: Vec<String> = self.db.with(|c| {
            let tx = c.transaction()?;
            let old = {
                // An undo that still has to read the old versions keeps them.
                let mut q = tx.prepare(
                    "SELECT id FROM trips t WHERE expires < ?1
                     AND NOT EXISTS (SELECT 1 FROM jobs j WHERE j.batch = t.id AND j.state NOT IN ('done', 'skipped', 'cancelled'))
                     AND NOT EXISTS (SELECT 1 FROM trips u JOIN jobs j ON j.batch = u.id
                                     WHERE u.undoes = t.id AND j.state NOT IN ('done', 'skipped', 'cancelled'))",
                )?;
                q.query_map([now], |r| r.get(0))?.collect::<rusqlite::Result<Vec<String>>>()?
            };
            for id in &old {
                // The record of a delivery outlives the old versions.
                let keep = tx.execute("UPDATE trips SET id = id WHERE id = ?1 AND stage = 'done' AND created > ?2", params![id, now - 365 * DAY])?;
                if keep > 0 {
                    tx.execute("UPDATE changes SET file = NULL, bytes = 0, why = coalesce(why, 'Its date has passed.') WHERE trip = ?1", [id])?;
                    continue;
                }
                tx.execute("DELETE FROM changes WHERE trip = ?1", [id])?;
                tx.execute("DELETE FROM trips WHERE id = ?1", [id])?;
            }
            tx.commit()?;
            Ok(old)
        })?;
        for id in old {
            let _ = std::fs::remove_dir_all(self.dir.join(id));
        }
        let kept: Vec<(i64, String, u64)> = self.db.with(|c| {
            let mut q = c.prepare("SELECT rowid, file, bytes FROM changes WHERE file IS NOT NULL ORDER BY at DESC")?;
            Ok(q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<rusqlite::Result<_>>()?)
        })?;
        let mut total = 0;
        for (id, file, bytes) in kept {
            total += bytes;
            if total > MOST {
                let _ = std::fs::remove_file(self.dir.join(file));
                self.db.with(|c| Ok(c.execute("UPDATE changes SET file = NULL, bytes = 0, why = 'It was removed to save space.' WHERE rowid = ?1", [id])?))?;
            }
        }
        Ok(())
    }

    /// What the old versions take on this PC.
    pub fn size(&self) -> Result<u64> {
        self.db.with(|c| Ok(c.query_row("SELECT coalesce(sum(bytes), 0) FROM changes", [], |r| r.get(0))?))
    }

    pub fn is_ours(&self, p: &str) -> bool {
        native(p).starts_with(&self.dir)
    }
}

// ---- saved routes

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Route {
    pub id: i64,
    pub name: String,
    pub left_site: i64,
    pub left: String,
    pub right_site: i64,
    pub right: String,
    pub options: sync::SyncOptions,
    /// A page of the site that is looked at after a delivery.
    pub web: Option<String>,
    pub last_run: Option<i64>,
}

/// How both sides looked when a route last left them equal.
#[derive(Debug, Default)]
pub struct Baseline(std::collections::HashMap<String, (Option<Fingerprint>, Option<Fingerprint>)>);

impl Baseline {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    pub fn get(&self, key: &str) -> Option<&(Option<Fingerprint>, Option<Fingerprint>)> {
        self.0.get(key)
    }
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.keys()
    }
}

fn remember(tx: &Transaction<'_>, route: i64, key: &str, l: Option<&Fingerprint>, r: Option<&Fingerprint>) -> Result<()> {
    tx.prepare_cached(
        "INSERT INTO route_files (route, path, l, r) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (route, path) DO UPDATE SET l = coalesce(excluded.l, l), r = coalesce(excluded.r, r)",
    )?
    .execute(params![route, key, l.map(json).transpose()?, r.map(json).transpose()?])?;
    Ok(())
}

/// An undo, an edit or a copy by hand changes files that routes remember. They
/// must not take it for the work of somebody else.
fn note_own_work(tx: &Transaction<'_>, site: i64, p: &str, now: &Fingerprint) -> Result<()> {
    let mut q = tx.prepare_cached("SELECT id, left_site, left_path, right_site, right_path FROM routes WHERE left_site = ?1 OR right_site = ?1")?;
    let routes = q
        .query_map([site], |r| Ok((r.get::<_, i64>(0)?, (r.get::<_, i64>(1)?, r.get::<_, String>(2)?), (r.get::<_, i64>(3)?, r.get::<_, String>(4)?))))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id, left, right) in routes {
        let windows = crate::platform::FOLDS_CASE && (left.0 == LOCAL || right.0 == LOCAL);
        for (side, column) in [(&left, "l"), (&right, "r")] {
            if side.0 == site
                && let Some(rel) = path::relative(&side.1, p)
            {
                tx.execute(&format!("UPDATE route_files SET {column} = ?3 WHERE route = ?1 AND path = ?2"), params![id, sync::key(rel, windows), json(now)?])?;
            }
        }
    }
    Ok(())
}

pub struct Routes(pub Db);

impl Routes {
    pub fn all(&self) -> Result<Vec<Route>> {
        self.0.with(|c| {
            let mut q = c.prepare("SELECT id, name, left_site, left_path, right_site, right_path, options, last_run, web FROM routes ORDER BY name COLLATE NOCASE, id")?;
            let rows = q.query_map([], |r| {
                Ok((
                    Route {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        left_site: r.get(2)?,
                        left: r.get(3)?,
                        right_site: r.get(4)?,
                        right: r.get(5)?,
                        options: sync::SyncOptions::default(),
                        last_run: r.get(7)?,
                        web: r.get(8)?,
                    },
                    r.get::<_, String>(6)?,
                ))
            })?;
            let mut out = vec![];
            for row in rows {
                let (mut r, o) = row?;
                r.options = serde_json::from_str(&o)?;
                out.push(r);
            }
            Ok(out)
        })
    }

    pub fn get(&self, id: i64) -> Result<Route> {
        self.all()?.into_iter().find(|r| r.id == id).ok_or_else(|| AppError::new(ErrorKind::NotFound, "This route was deleted."))
    }

    pub fn save(&self, r: &Route) -> Result<i64> {
        let name = r.name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return Err(AppError::invalid("Give the route a name of up to 80 characters."));
        }
        if r.left_site == LOCAL && r.right_site == LOCAL && r.left == r.right {
            return Err(AppError::invalid("Both sides are the same folder."));
        }
        self.0.with(|c| {
            let tx = c.transaction()?;
            let options = json(&r.options)?;
            let id = if r.id == 0 {
                tx.execute(
                    "INSERT INTO routes (name, left_site, left_path, right_site, right_path, options, web) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                    params![name, r.left_site, r.left, r.right_site, r.right, options, r.web],
                )?;
                tx.last_insert_rowid()
            } else {
                tx.execute("UPDATE routes SET name = ?2, options = ?3, web = ?4 WHERE id = ?1", params![r.id, name, options, r.web])?;
                r.id
            };
            tx.commit()?;
            Ok(id)
        })
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.0.with(|c| {
            let tx = c.transaction()?;
            tx.execute("DELETE FROM route_files WHERE route = ?1", [id])?;
            tx.execute("DELETE FROM routes WHERE id = ?1", [id])?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn used(&self, id: i64) -> Result<()> {
        self.0.with(|c| Ok(c.execute("UPDATE routes SET last_run = ?2 WHERE id = ?1", params![id, now_ms()])?))?;
        Ok(())
    }

    pub fn baseline(&self, id: i64) -> Result<Baseline> {
        self.0.with(|c| {
            let mut q = c.prepare("SELECT path, l, r FROM route_files WHERE route = ?1")?;
            let print = |s: Option<String>| s.and_then(|s| serde_json::from_str(&s).ok());
            let rows = q.query_map([id], |r| Ok((r.get::<_, String>(0)?, (print(r.get(1)?), print(r.get(2)?)))))?;
            Ok(Baseline(rows.collect::<rusqlite::Result<_>>()?))
        })
    }

    /// Files found equal by a comparison need no guessing next time.
    pub fn seen_equal(&self, id: i64, same: &[(String, Fingerprint, Fingerprint)]) -> Result<()> {
        self.0.with(|c| {
            let tx = c.transaction()?;
            for (k, l, r) in same {
                remember(&tx, id, k, Some(l), Some(r))?;
            }
            tx.commit()?;
            Ok(())
        })
    }
}
