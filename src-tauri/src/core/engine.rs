// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Moves one file, safely.
//!
//! 1. Look at both sides and apply the conflict rule.
//! 2. Write to a temporary name next to the target.
//! 3. Check that the source did not change, the target did not change and the
//!    temporary file is complete.
//! 4. Rename it into place.
//!
//! The caller saves `FileJob` after every step, so the same call continues a
//! transfer after a pause, a lost connection or a crash.

use super::limiter::Limiter;
use super::remote::{Checkpoint, Entry, EntryKind, Fingerprint, Remote, WriteMeta, mkdir_all, path};
use crate::error::{AppError, ErrorKind, Result};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConflictRule {
    #[default]
    Ask,
    Overwrite,
    /// Overwrite only when the source is newer.
    Newer,
    /// Overwrite only when size or time differ.
    Different,
    Skip,
    KeepBoth,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Target {
    /// Not looked at yet.
    #[default]
    Unknown,
    Absent,
    /// The file we have permission to replace.
    Present(Fingerprint),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Copying,
    /// The temporary file is complete and is being renamed into place.
    Committing,
    /// Complete and proven, waiting for the rest of its delivery.
    Staged,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileJob {
    pub src_path: String,
    pub dst_path: String,
    pub rule: ConflictRule,
    /// Makes temporary names unique and stable for this job.
    pub tag: String,
    #[serde(default)]
    pub source: Option<Fingerprint>,
    #[serde(default)]
    pub target: Target,
    #[serde(default)]
    pub phase: Phase,
    #[serde(default)]
    pub checkpoint: Checkpoint,
    /// Data has been sent, even if none of it was confirmed.
    #[serde(default)]
    pub begun: bool,
    #[serde(default)]
    pub storage_class: Option<String>,
    /// Permissions to give a file that is put back.
    #[serde(default)]
    pub mode: Option<u32>,
    /// The last step was interrupted, so the file there may already be ours.
    #[serde(default)]
    pub recommit: bool,
    /// Part of a delivery: stop before the file is put in place.
    #[serde(default)]
    pub together: bool,
    /// The whole delivery is there, so this file may be put in place.
    #[serde(default)]
    pub go: bool,
    /// Read the stored file back and compare it with the source.
    #[serde(default)]
    pub prove: bool,
    /// SHA-256 of the content that was read back.
    #[serde(default)]
    pub sha: Option<String>,
}

impl FileJob {
    pub fn temp(&self) -> String {
        path::temp_path(&self.dst_path, &self.tag)
    }
    pub fn backup(&self) -> String {
        path::backup_path(&self.dst_path, &self.tag)
    }
    fn restart(&mut self) {
        self.checkpoint = Checkpoint::default();
        self.begun = false;
        self.phase = Phase::Copying;
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub keep_times: bool,
    /// Read everything back and compare, not just the size.
    pub verify_content: bool,
}

// One of these exists per file transfer, so its size does not matter.
#[allow(clippy::large_enum_variant)]
#[derive(Debug)]
pub enum Outcome {
    Done { bytes: u64 },
    Skipped { reason: &'static str },
    /// The rule says to ask, or the target changed behind our back.
    NeedsDecision { source: Entry, target: Entry },
    /// `stop` was triggered; what is stored so far is in the checkpoint.
    Stopped,
    /// Uploaded and proven, but not visible yet.
    Staged,
}

#[async_trait::async_trait]
pub trait Observer: Send + Sync {
    fn progress(&self, done: u64, size: u64);
    fn save(&self, job: &FileJob) -> Result<()>;
    /// The last moment to look at what is about to be replaced.
    async fn keep(&self, _dst: &dyn Remote, _job: &FileJob, _stop: &CancellationToken) -> Result<()> {
        Ok(())
    }
}

/// The most an upload has on its way without a confirmation.
const UNCONFIRMED: u64 = 4 * 1024 * 1024;
const TAIL: u64 = 64 * 1024;
const SAVE_EVERY: std::time::Duration = std::time::Duration::from_secs(1);

pub(crate) async fn read_all(r: &dyn Remote, p: &str, at: u64, len: u64) -> Result<Vec<u8>> {
    let mut s = r.read(p, at, Some(len)).await?;
    let mut out = Vec::with_capacity(len as usize);
    while let Some(b) = s.next().await {
        out.extend_from_slice(&b?);
    }
    Ok(out)
}

/// SHA-256 of what is stored there now.
pub async fn hash(r: &dyn Remote, p: &str, stop: &CancellationToken) -> Result<String> {
    let mut s = r.read(p, 0, None).await?;
    let mut h = Sha256::new();
    loop {
        let part = tokio::select! {
            _ = stop.cancelled() => return Err(AppError::cancelled()),
            x = s.next() => x,
        };
        let Some(b) = part else { return Ok(hex::encode(h.finalize())) };
        h.update(&b?);
    }
}

/// Stream both files and compare them.
pub async fn same_content(a: (&dyn Remote, &str), b: (&dyn Remote, &str), stop: &CancellationToken) -> Result<bool> {
    Ok(prove(a, b, stop).await?.is_some())
}

/// The SHA-256 of both files if they are equal.
pub async fn prove(
    a: (&dyn Remote, &str),
    b: (&dyn Remote, &str),
    stop: &CancellationToken,
) -> Result<Option<String>> {
    let mut hash = Sha256::new();
    let (mut sa, mut sb) = (a.0.read(a.1, 0, None).await?, b.0.read(b.1, 0, None).await?);
    let (mut ba, mut bb) = (bytes::Bytes::new(), bytes::Bytes::new());
    loop {
        if stop.is_cancelled() {
            return Err(AppError::cancelled());
        }
        if ba.is_empty()
            && let Some(n) = sa.next().await
        {
            ba = n?;
        }
        if bb.is_empty()
            && let Some(n) = sb.next().await
        {
            bb = n?;
        }
        if ba.is_empty() || bb.is_empty() {
            return Ok((ba.is_empty() && bb.is_empty()).then(|| hex::encode(hash.finalize())));
        }
        let n = ba.len().min(bb.len());
        let part = ba.split_to(n);
        if part != bb.split_to(n) {
            return Ok(None);
        }
        hash.update(&part);
    }
}

enum Verdict {
    Go,
    Skip(&'static str),
    Ask,
    KeepBoth,
}

fn decide(rule: ConflictRule, src: &Entry, dst: &Entry, slack: i64) -> Verdict {
    match rule {
        ConflictRule::Ask => Verdict::Ask,
        ConflictRule::Overwrite => Verdict::Go,
        ConflictRule::Skip => Verdict::Skip("A file with this name was already there."),
        ConflictRule::KeepBoth => Verdict::KeepBoth,
        ConflictRule::Newer => match (src.mtime, dst.mtime) {
            (Some(a), Some(b)) if a > b + slack => Verdict::Go,
            (Some(_), Some(_)) => Verdict::Skip("The file already there is the same age or newer."),
            // Without dates there is nothing to base the rule on.
            _ => Verdict::Ask,
        },
        ConflictRule::Different => {
            let same = src.size == dst.size
                && matches!((src.mtime, dst.mtime), (Some(a), Some(b)) if (a - b).abs() <= slack.max(1000));
            if same { Verdict::Skip("The same file was already there.") } else { Verdict::Go }
        }
    }
}

async fn free_name(dst: &dyn Remote, wanted: &str) -> Result<String> {
    let (dir, name) = (path::parent(wanted), path::name(wanted));
    for n in 2..10_000 {
        let p = path::join(&dir, &path::numbered(name, n));
        if dst.stat(&p).await?.is_none() {
            return Ok(p);
        }
    }
    Err(AppError::new(ErrorKind::AlreadyExists, "There are too many files with this name."))
}

/// Remove every trace of an unfinished transfer.
pub async fn cleanup(dst: &dyn Remote, job: &FileJob) -> Result<()> {
    if dst.caps().temp_rename {
        let backup = job.backup();
        if job.phase == Phase::Committing && dst.stat(&backup).await?.is_some() {
            if dst.stat(&job.dst_path).await?.is_none() {
                dst.rename(&backup, &job.dst_path, false).await?;
            } else {
                dst.remove_file(&backup).await?;
            }
        }
        if dst.stat(&job.temp()).await?.is_some() {
            dst.remove_file(&job.temp()).await?;
        }
        return Ok(());
    }
    dst.discard(&job.dst_path, &job.checkpoint).await
}

/// Put the finished temporary file in place. Safe to call again after a crash.
async fn commit(dst: &dyn Remote, job: &FileJob) -> Result<()> {
    let (temp, backup) = (job.temp(), job.backup());
    let replace = dst.stat(&job.dst_path).await?.is_some();
    if !replace || dst.caps().atomic_replace {
        dst.rename(&temp, &job.dst_path, true).await?;
    } else {
        // Set the old file aside instead of deleting it, so a failure in between
        // never leaves the user with nothing.
        if dst.stat(&backup).await?.is_some() {
            dst.remove_file(&backup).await?;
        }
        dst.rename(&job.dst_path, &backup, false).await?;
        if let Err(e) = dst.rename(&temp, &job.dst_path, false).await {
            let _ = dst.rename(&backup, &job.dst_path, false).await;
            return Err(e);
        }
    }
    if dst.stat(&backup).await.ok().flatten().is_some() {
        let _ = dst.remove_file(&backup).await;
    }
    Ok(())
}

/// Work out what happened if we stopped in the middle of `commit`.
async fn recover_commit(dst: &dyn Remote, job: &mut FileJob, size: u64) -> Result<bool> {
    if !dst.caps().temp_rename {
        // The object may or may not have been completed. Sending it again is safe,
        // and whatever is there now is either the old file or our own.
        job.target = match dst.stat(&job.dst_path).await? {
            Some(e) => Target::Present(e.fingerprint()),
            None => Target::Absent,
        };
        job.recommit = true;
        job.restart();
        return Ok(false);
    }
    let temp = dst.stat(&job.temp()).await?;
    let there = dst.stat(&job.dst_path).await?;
    match (temp, there) {
        (Some(t), _) if t.size == Some(size) => {
            commit(dst, job).await?;
            Ok(true)
        }
        (None, Some(t)) if t.size == Some(size) => {
            if dst.stat(&job.backup()).await?.is_some() {
                dst.remove_file(&job.backup()).await?;
            }
            Ok(true)
        }
        (_, there) => {
            if there.is_none() && dst.stat(&job.backup()).await?.is_some() {
                dst.rename(&job.backup(), &job.dst_path, false).await?;
            }
            job.restart();
            Ok(false)
        }
    }
}

pub struct Transfer<'a> {
    pub src: &'a dyn Remote,
    pub dst: &'a dyn Remote,
    pub options: Options,
    pub limiter: &'a Limiter,
    pub stop: &'a CancellationToken,
    pub observer: &'a dyn Observer,
}

impl Transfer<'_> {
    /// `None` means go ahead; `job.target` then says what may be replaced.
    async fn check_target(&self, job: &mut FileJob, source: &Entry) -> Result<Option<Outcome>> {
        let now = self.dst.stat(&job.dst_path).await?;
        let Some(there) = now else {
            job.target = Target::Absent;
            return Ok(None);
        };
        if there.is_dir_like() {
            return Err(AppError::new(ErrorKind::AlreadyExists, format!("“{}” is a folder on the other side.", there.name))
                .hint("Rename one of them, then retry."));
        }
        if matches!(&job.target, Target::Present(f) if f.matches(&there.fingerprint())) {
            return Ok(None);
        }
        // Something we did not expect is there now, so a rule that was satisfied
        // once has to be asked again.
        let slack = self.src.caps().mtime_slack_ms.max(self.dst.caps().mtime_slack_ms);
        match decide(job.rule, source, &there, slack) {
            Verdict::Go => {
                job.target = Target::Present(there.fingerprint());
                Ok(None)
            }
            Verdict::Skip(reason) => Ok(Some(Outcome::Skipped { reason })),
            Verdict::Ask => Ok(Some(Outcome::NeedsDecision { source: source.clone(), target: there })),
            Verdict::KeepBoth => {
                let free = free_name(self.dst, &job.dst_path).await?;
                if job.begun || job.checkpoint.offset > 0 {
                    cleanup(self.dst, job).await?;
                    job.restart();
                }
                job.dst_path = free;
                job.target = Target::Absent;
                Ok(None)
            }
        }
    }

    /// Keep the old version, then make sure it is still the one being replaced.
    async fn keep_and_check(&self, job: &mut FileJob, source: &Entry) -> Result<Option<Outcome>> {
        for _ in 0..5 {
            let (seen, at) = (job.target.clone(), job.dst_path.clone());
            self.observer.keep(self.dst, job, self.stop).await?;
            let outcome = self.check_target(job, source).await?;
            if outcome.is_some() || (job.target == seen || job.dst_path != at) {
                return Ok(outcome);
            }
        }
        Err(AppError::new(ErrorKind::Timeout, format!("“{}” keeps changing on the other side.", source.name)))
    }

    /// The end of what is stored must equal the same bytes of the source.
    async fn tail_matches(&self, job: &FileJob, start: u64) -> Result<bool> {
        if start == 0 || !self.dst.caps().temp_rename {
            // S3 confirmed every finished part with its checksum already.
            return Ok(true);
        }
        let n = start.min(TAIL);
        let temp = job.temp();
        let (a, b) = tokio::try_join!(
            read_all(self.src, &job.src_path, start - n, n),
            read_all(self.dst, &temp, start - n, n)
        )?;
        Ok(a == b && a.len() as u64 == n)
    }

    /// A lost line takes the last confirmations with it, although the data has
    /// arrived. Without this a line that keeps dropping would send the same part
    /// for ever. Only bytes that equal the source count.
    async fn claim_unconfirmed(&self, job: &mut FileJob, stored: u64) -> Result<()> {
        let temp = job.temp();
        let end = stored.min(job.checkpoint.offset + UNCONFIRMED);
        while job.checkpoint.offset < end {
            let at = job.checkpoint.offset;
            let n = (end - at).min(TAIL);
            let (a, b) = tokio::try_join!(read_all(self.src, &job.src_path, at, n), read_all(self.dst, &temp, at, n))?;
            if a != b || a.len() as u64 != n {
                break;
            }
            job.checkpoint.offset += n;
        }
        self.observer.save(job)
    }

    pub async fn run(&self, job: &mut FileJob) -> Result<Outcome> {
        let resumed = job.begun;
        self.attempt(job).await.map_err(|e| {
            // After a lost line a server can keep the partial file open for a
            // while. Some only say "failure" then, and waiting solves it.
            if resumed && e.kind == ErrorKind::Internal {
                tracing::info!(error = %e.message, "a started transfer was refused, trying again later");
                AppError::new(ErrorKind::Timeout, format!("The server is not ready to continue “{}”.", path::name(&job.dst_path))).hint(e.message)
            } else {
                e
            }
        })
    }

    /// Put a waiting file in place. The source is not looked at any more: what
    /// was proven is what goes live.
    async fn switch(&self, job: &mut FileJob, print: &Fingerprint) -> Result<Outcome> {
        let lost = || {
            AppError::new(ErrorKind::VerifyFailed, format!("“{}” is no longer waiting on the server.", path::name(&job.dst_path)))
                .hint("Retry sends it again.")
        };
        let lost = lost();
        if job.phase == Phase::Committing {
            return if recover_commit(self.dst, job, print.size).await? { Ok(Outcome::Done { bytes: print.size }) } else { Err(lost) };
        }
        if self.dst.stat(&job.temp()).await?.and_then(|e| e.size) != Some(print.size) {
            job.restart();
            self.observer.save(job)?;
            return Err(lost);
        }
        let source = Entry { size: Some(print.size), mtime: print.mtime, ..Entry::new(&job.src_path, EntryKind::File) };
        let at = job.dst_path.clone();
        if let Some(outcome) = self.keep_and_check(job, &source).await? {
            if matches!(outcome, Outcome::Skipped { .. }) {
                cleanup(self.dst, job).await?;
            }
            self.observer.save(job)?;
            return Ok(outcome);
        }
        if at != job.dst_path {
            self.observer.save(job)?;
            return Box::pin(self.run(job)).await;
        }
        job.phase = Phase::Committing;
        self.observer.save(job)?;
        commit(self.dst, job).await?;
        Ok(Outcome::Done { bytes: print.size })
    }

    async fn attempt(&self, job: &mut FileJob) -> Result<Outcome> {
        if job.go
            && matches!(job.phase, Phase::Staged | Phase::Committing)
            && let Some(print) = job.source.clone()
        {
            return self.switch(job, &print).await;
        }
        let source = self.src.stat(&job.src_path).await?.ok_or_else(|| AppError::not_found(&job.src_path))?;
        if !source.is_file_like() || source.kind == EntryKind::Other {
            return Err(AppError::invalid(format!("“{}” is not a file that can be copied.", source.name)));
        }
        let print = source.fingerprint();
        let size = print.size;

        // A partial copy is only useful if it belongs to exactly this version.
        if let Some(old) = &job.source
            && !old.matches(&print)
        {
            cleanup(self.dst, job).await?;
            job.restart();
        }
        job.source = Some(print.clone());
        if job.phase == Phase::Staged {
            if self.dst.stat(&job.temp()).await?.and_then(|e| e.size) == Some(size) {
                let at = job.dst_path.clone();
                let outcome = self.check_target(job, &source).await?;
                if matches!(outcome, Some(Outcome::Skipped { .. })) {
                    cleanup(self.dst, job).await?;
                }
                if outcome.is_some() || job.dst_path == at {
                    return Ok(outcome.unwrap_or(Outcome::Staged));
                }
            }
            job.restart();
        }
        if job.phase == Phase::Committing && recover_commit(self.dst, job, size).await? {
            return Ok(Outcome::Done { bytes: size });
        }
        if let Some(outcome) = self.check_target(job, &source).await? {
            return Ok(outcome);
        }
        mkdir_all(self.dst, &path::parent(&job.dst_path)).await?;
        self.observer.save(job)?;

        let direct = !self.dst.caps().temp_rename;
        let write_path = if direct { job.dst_path.clone() } else { job.temp() };
        let meta = WriteMeta {
            size,
            content_type: mime_guess::from_path(&job.dst_path).first_raw().map(str::to_string),
            storage_class: job.storage_class.clone(),
        };
        let resume = (job.checkpoint != Checkpoint::default()).then(|| job.checkpoint.clone());
        let start = resume.as_ref().map_or(0, |c| c.offset);
        if (start > 0 || job.begun) && self.dst.caps().resume_upload && !direct {
            let stored = self.dst.stat(&write_path).await?.and_then(|e| e.size).unwrap_or(0);
            let have = stored.min(start);
            if (have == 0 && start > 0) || !self.tail_matches(job, have).await? {
                tracing::info!(path = %job.dst_path, "partial file does not match, starting over");
                cleanup(self.dst, job).await?;
                job.restart();
            } else if stored > start {
                self.claim_unconfirmed(job, stored.min(size)).await?;
            }
        }
        let resume = (job.checkpoint != Checkpoint::default()).then(|| job.checkpoint.clone());
        let opened = self.dst.open_write(&write_path, resume, meta).await?;
        job.begun = true;
        let (mut writer, mut done) = (opened.writer, opened.start);
        self.observer.progress(done, size);

        let mut saved = tokio::time::Instant::now();
        let copied: Result<bool> = async {
            if done == size {
                return Ok(true);
            }
            let mut stream = self.src.read(&job.src_path, done, None).await?;
            loop {
                let next = tokio::select! {
                    biased;
                    () = self.stop.cancelled() => return Ok(false),
                    n = stream.next() => n,
                };
                let Some(chunk) = next else { return Ok(true) };
                let mut chunk = chunk?;
                while !chunk.is_empty() {
                    let piece = chunk.split_to(chunk.len().min(self.limiter.piece()));
                    let n = piece.len();
                    tokio::select! {
                        biased;
                        () = self.stop.cancelled() => return Ok(false),
                        () = self.limiter.take(n) => {}
                    }
                    writer.write(piece).await?;
                    done += n as u64;
                    self.observer.progress(done.min(size), size);
                }
                if saved.elapsed() >= SAVE_EVERY {
                    saved = tokio::time::Instant::now();
                    job.checkpoint = writer.checkpoint();
                    self.observer.save(job)?;
                }
            }
        }
        .await;
        match copied {
            Ok(true) => {}
            Ok(false) => {
                job.checkpoint = writer.suspend().await?;
                self.observer.save(job)?;
                return Ok(Outcome::Stopped);
            }
            Err(e) => {
                job.checkpoint = writer.checkpoint();
                self.observer.save(job)?;
                return Err(e);
            }
        }

        // Everything below happens before the target is touched.
        let changed = || {
            AppError::new(ErrorKind::SourceChanged, format!("“{}” changed while it was being copied.", source.name))
                .hint("Ferrybox starts it again. Close programs that are writing to it.")
        };
        let again = self.src.stat(&job.src_path).await?;
        if done != size || !again.is_some_and(|e| e.fingerprint().matches(&print)) {
            drop(writer);
            cleanup(self.dst, job).await?;
            job.restart();
            job.source = None;
            self.observer.save(job)?;
            return Err(changed());
        }
        if direct {
            // The object appears with this request, so check the target first.
            job.checkpoint = writer.checkpoint();
            let kept = self.keep_and_check(job, &source).await;
            if matches!(&kept, Err(e) if e.kind == ErrorKind::Cancelled) {
                job.checkpoint = writer.suspend().await?;
                self.observer.save(job)?;
                return Ok(Outcome::Stopped);
            }
            if let Some(outcome) = kept? {
                job.checkpoint = writer.suspend().await?;
                self.observer.save(job)?;
                return Ok(outcome);
            }
            job.phase = Phase::Committing;
            self.observer.save(job)?;
            writer.finish().await.inspect_err(|_| job.phase = Phase::Copying)?;
            let stored = self.dst.stat(&job.dst_path).await?;
            if stored.and_then(|e| e.size) != Some(size) {
                return Err(incomplete(&source.name));
            }
            if job.prove {
                job.sha = prove((self.src, &job.src_path), (self.dst, &job.dst_path), self.stop).await?;
                if job.sha.is_none() {
                    job.restart();
                    return Err(AppError::new(ErrorKind::VerifyFailed, format!("“{}” is not the same on the server as here.", source.name)).hint("Retry sends it again."));
                }
            }
            return Ok(Outcome::Done { bytes: size });
        }

        writer.finish().await?;
        job.checkpoint = Checkpoint { offset: size, state: None };
        self.observer.save(job)?;
        let temp = job.temp();
        let mut complete = self.dst.stat(&temp).await?.and_then(|e| e.size) == Some(size);
        if complete && (self.options.verify_content || job.prove) {
            job.sha = prove((self.src, &job.src_path), (self.dst, &temp), self.stop).await?;
            complete = job.sha.is_some();
        }
        if !complete {
            cleanup(self.dst, job).await?;
            job.restart();
            self.observer.save(job)?;
            return Err(incomplete(&source.name));
        }
        if self.options.keep_times
            && self.dst.caps().set_mtime
            && let Some(t) = source.mtime
        {
            // Nice to have; some servers refuse.
            let _ = self.dst.set_mtime(&temp, t).await;
        }
        let before = job.dst_path.clone();
        if let Some(outcome) = self.keep_and_check(job, &source).await? {
            self.observer.save(job)?;
            return Ok(outcome);
        }
        if before != job.dst_path {
            // "Keep both" picked a new name after a late surprise. Start over there.
            self.observer.save(job)?;
            return Box::pin(self.run(job)).await;
        }
        let mode = match (job.mode, &job.target) {
            (Some(m), _) => Some(m),
            (None, Target::Present(_)) if self.dst.caps().chmod => self.dst.stat(&job.dst_path).await?.and_then(|e| e.mode),
            _ => None,
        };
        if self.dst.caps().chmod
            && let Some(mode) = mode
        {
            let _ = self.dst.set_mode(&temp, mode).await;
        }
        if job.together && !job.go {
            job.phase = Phase::Staged;
            self.observer.save(job)?;
            return Ok(Outcome::Staged);
        }
        job.phase = Phase::Committing;
        self.observer.save(job)?;
        commit(self.dst, job).await?;
        Ok(Outcome::Done { bytes: size })
    }
}

fn incomplete(name: &str) -> AppError {
    AppError::new(ErrorKind::VerifyFailed, format!("“{name}” did not arrive complete. The file already there was left alone."))
        .hint("Retry the transfer. If it fails again, the disk on the other side may be full.")
}
