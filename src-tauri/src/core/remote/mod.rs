// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! The protocol trait. Local disks and every server type implement the same
//! interface, so the transfer engine, compare and sync work between any two.

pub mod ftp;
pub mod local;
pub mod path;
mod pump;
pub mod sample;
pub mod s3;
pub mod sftp;
pub mod tls;
pub mod webdav;

use crate::error::{AppError, ErrorKind, Result};
use async_trait::async_trait;
use bytes::Bytes;
use futures::stream::BoxStream;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum EntryKind {
    File,
    Dir,
    Symlink,
    Other,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub kind: EntryKind,
    /// For links: whether the target is a folder.
    #[serde(default)]
    pub link_dir: bool,
    /// Marked as hidden by Windows.
    #[serde(default)]
    pub hidden: bool,
    pub size: Option<u64>,
    /// Milliseconds since the Unix epoch.
    pub mtime: Option<i64>,
    pub mode: Option<u32>,
    pub owner: Option<String>,
    pub group: Option<String>,
    pub etag: Option<String>,
}

impl Entry {
    pub fn new(path: &str, kind: EntryKind) -> Self {
        Self {
            name: path::name(path).to_string(),
            path: path.to_string(),
            kind,
            link_dir: false,
            hidden: false,
            size: None,
            mtime: None,
            mode: None,
            owner: None,
            group: None,
            etag: None,
        }
    }
    /// Can be opened as a folder.
    pub fn is_dir_like(&self) -> bool {
        self.kind == EntryKind::Dir || (self.kind == EntryKind::Symlink && self.link_dir)
    }
    pub fn is_file_like(&self) -> bool {
        self.kind == EntryKind::File || (self.kind == EntryKind::Symlink && !self.link_dir)
    }
    pub fn fingerprint(&self) -> Fingerprint {
        Fingerprint { size: self.size.unwrap_or(0), mtime: self.mtime, etag: self.etag.clone() }
    }
}

/// Enough to notice that a file is no longer the one we looked at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fingerprint {
    pub size: u64,
    pub mtime: Option<i64>,
    pub etag: Option<String>,
}

impl Fingerprint {
    pub fn matches(&self, other: &Fingerprint) -> bool {
        if self.size != other.size {
            return false;
        }
        if let (Some(a), Some(b)) = (&self.etag, &other.etag) {
            return a == b;
        }
        match (self.mtime, other.mtime) {
            // Whole seconds: SFTP and FTP do not carry anything finer.
            (Some(a), Some(b)) => a.div_euclid(1000) == b.div_euclid(1000),
            _ => true,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Caps {
    /// A partly written upload can be continued later.
    pub resume_upload: bool,
    /// Uploads go to a temporary name and are renamed into place. When false the
    /// server only shows the finished object, so no temporary name is needed.
    pub temp_rename: bool,
    /// A rename can replace an existing file in one step.
    pub atomic_replace: bool,
    pub chmod: bool,
    pub set_mtime: bool,
    pub presign: bool,
    pub object_metadata: bool,
    /// How far apart two equal modification times may look.
    pub mtime_slack_ms: i64,
    /// Transfers that can run side by side.
    pub max_parallel: usize,
}

/// How far an upload has safely got. `state` is protocol specific, for example
/// the S3 upload id and finished parts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Checkpoint {
    pub offset: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<serde_json::Value>,
}

#[derive(Debug, Clone, Default)]
pub struct WriteMeta {
    pub size: u64,
    pub content_type: Option<String>,
    pub storage_class: Option<String>,
}

pub type ByteStream = BoxStream<'static, Result<Bytes>>;

#[async_trait]
pub trait RemoteWriter: Send {
    async fn write(&mut self, chunk: Bytes) -> Result<()>;
    /// Bytes known to be stored by the other side, always counted from the start
    /// of the file with no gaps.
    fn checkpoint(&mut self) -> Checkpoint;
    /// Stop early but keep what is already stored so it can be resumed.
    async fn suspend(self: Box<Self>) -> Result<Checkpoint>;
    /// Everything was written; close and confirm.
    async fn finish(self: Box<Self>) -> Result<()>;
}

pub struct OpenedWriter {
    pub writer: Box<dyn RemoteWriter>,
    /// Where the source must be read from.
    pub start: u64,
}

#[async_trait]
pub trait Remote: Send + Sync {
    fn caps(&self) -> Caps;
    async fn home(&self) -> Result<String>;
    async fn list(&self, path: &str) -> Result<Vec<Entry>>;
    /// `None` when nothing exists there.
    async fn stat(&self, path: &str) -> Result<Option<Entry>>;
    async fn mkdir(&self, path: &str) -> Result<()>;
    async fn remove_file(&self, path: &str) -> Result<()>;
    /// Only removes an empty folder.
    async fn remove_dir(&self, path: &str) -> Result<()>;
    /// With `replace`, an existing file at `to` is replaced if `atomic_replace` is
    /// set. Without it an existing target is an error.
    async fn rename(&self, from: &str, to: &str, replace: bool) -> Result<()>;
    async fn read(&self, path: &str, offset: u64, len: Option<u64>) -> Result<ByteStream>;
    async fn open_write(&self, path: &str, resume: Option<Checkpoint>, meta: WriteMeta) -> Result<OpenedWriter>;
    /// Throw away whatever `checkpoint` refers to that is not a visible file.
    async fn discard(&self, _path: &str, _checkpoint: &Checkpoint) -> Result<()> {
        Ok(())
    }
    async fn set_mode(&self, _path: &str, _mode: u32) -> Result<()> {
        Err(AppError::unsupported("changing permissions"))
    }
    async fn set_mtime(&self, _path: &str, _mtime_ms: i64) -> Result<()> {
        Err(AppError::unsupported("changing modification times"))
    }
    /// S3-only extras.
    fn as_s3(&self) -> Option<&s3::S3Remote> {
        None
    }
    /// False once the connection is known to be gone.
    fn is_alive(&self) -> bool {
        true
    }
}

/// Create a folder and any missing parents. An existing folder is fine.
pub async fn mkdir_all(remote: &dyn Remote, dir: &str) -> Result<()> {
    let mut missing = vec![];
    let mut cursor = dir.to_string();
    while !path::is_root(&cursor) {
        match remote.stat(&cursor).await? {
            Some(e) if e.is_dir_like() => break,
            Some(_) => {
                return Err(AppError::new(
                    ErrorKind::AlreadyExists,
                    format!("“{cursor}” is a file, so a folder cannot be created there."),
                )
                .hint("Rename or remove the file first."));
            }
            None => missing.push(cursor.clone()),
        }
        cursor = path::parent(&cursor);
    }
    for dir in missing.into_iter().rev() {
        if let Err(e) = remote.mkdir(&dir).await {
            // Another transfer may have created it at the same moment.
            match remote.stat(&dir).await {
                Ok(Some(found)) if found.is_dir_like() => {}
                _ => return Err(e),
            }
        }
    }
    Ok(())
}

/// Delete a file, link or whole folder. Links are removed, never followed.
pub async fn remove_all(
    remote: &dyn Remote,
    entry: &Entry,
    cancel: &tokio_util::sync::CancellationToken,
    progress: &(dyn Fn(u64) + Send + Sync),
) -> Result<u64> {
    let mut done = 0;
    if entry.kind != EntryKind::Dir {
        remote.remove_file(&entry.path).await?;
        progress(1);
        return Ok(1);
    }
    // Folders are pushed twice: once to list, once to remove when empty.
    let mut stack = vec![(entry.path.clone(), false)];
    while let Some((dir, listed)) = stack.pop() {
        if cancel.is_cancelled() {
            return Err(AppError::cancelled());
        }
        if listed {
            remote.remove_dir(&dir).await?;
            done += 1;
            progress(done);
            continue;
        }
        stack.push((dir.clone(), true));
        for child in remote.list(&dir).await? {
            if cancel.is_cancelled() {
                return Err(AppError::cancelled());
            }
            if child.kind == EntryKind::Dir {
                stack.push((child.path, false));
            } else {
                remote.remove_file(&child.path).await?;
                done += 1;
                progress(done);
            }
        }
    }
    Ok(done)
}
