// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use super::*;
use futures::StreamExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};

pub struct LocalRemote;

const CHUNK: usize = 256 * 1024;

pub fn native(p: &str) -> PathBuf {
    if cfg!(windows) {
        // "C:" alone means the current folder on C, not its root.
        let p = if p.len() == 2 && p.ends_with(':') { format!("{p}\\") } else { p.replace('/', "\\") };
        PathBuf::from(p)
    } else {
        PathBuf::from(p)
    }
}

pub fn from_native(p: &Path) -> Result<String> {
    path::normalize(&p.to_string_lossy(), true)
}

fn millis(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i64,
        Err(e) => -(e.duration().as_millis() as i64),
    }
}

fn entry(p: &str, meta: &std::fs::Metadata) -> Entry {
    let kind = if meta.file_type().is_symlink() {
        EntryKind::Symlink
    } else if meta.is_dir() {
        EntryKind::Dir
    } else if meta.is_file() {
        EntryKind::File
    } else {
        EntryKind::Other
    };
    let mut e = Entry::new(p, kind);
    e.size = (kind == EntryKind::File).then_some(meta.len());
    e.mtime = meta.modified().ok().map(millis);
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // FILE_ATTRIBUTE_HIDDEN
        e.hidden = meta.file_attributes() & 0x2 != 0;
    }
    e
}

#[cfg(windows)]
fn drives() -> Vec<Entry> {
    // Safe: takes no arguments and returns a bit mask.
    let mask = unsafe { windows::Win32::Storage::FileSystem::GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| Entry::new(&format!("{}:", (b'A' + i) as char), EntryKind::Dir))
        .collect()
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T> + Send + 'static) -> Result<T> {
    tokio::task::spawn_blocking(f)
        .await
        .map_err(|e| AppError::internal(format!("A background task stopped unexpectedly: {e}")))?
}

fn list_blocking(dir: &str) -> Result<Vec<Entry>> {
    let mut out = vec![];
    for item in std::fs::read_dir(native(dir))? {
        let Ok(item) = item else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        let p = path::join(dir, &name);
        // On Windows this comes from the listing itself and costs nothing extra.
        let Ok(meta) = item.metadata() else {
            out.push(Entry::new(&p, EntryKind::Other));
            continue;
        };
        let mut e = entry(&p, &meta);
        if e.kind == EntryKind::Symlink
            && let Ok(target) = std::fs::metadata(item.path())
        {
            e.link_dir = target.is_dir();
            e.size = target.is_file().then_some(target.len());
        }
        out.push(e);
    }
    Ok(out)
}

#[async_trait]
impl Remote for LocalRemote {
    fn caps(&self) -> Caps {
        Caps {
            resume_upload: true,
            temp_rename: true,
            atomic_replace: true,
            chmod: false,
            set_mtime: true,
            presign: false,
            object_metadata: false,
            mtime_slack_ms: 0,
            max_parallel: 64,
        }
    }

    async fn home(&self) -> Result<String> {
        let home = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).unwrap_or_else(|_| "/".into());
        path::normalize(&home, true)
    }

    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        #[cfg(windows)]
        if path::is_root(dir) {
            return blocking(|| Ok(drives())).await;
        }
        let dir = dir.to_string();
        blocking(move || list_blocking(&dir)).await
    }

    async fn stat(&self, p: &str) -> Result<Option<Entry>> {
        if path::is_root(p) {
            return Ok(Some(Entry::new("/", EntryKind::Dir)));
        }
        let p = p.to_string();
        blocking(move || {
            let meta = match std::fs::symlink_metadata(native(&p)) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.into()),
            };
            let mut e = entry(&p, &meta);
            if e.kind == EntryKind::Symlink
                && let Ok(target) = std::fs::metadata(native(&p))
            {
                e.link_dir = target.is_dir();
                e.size = target.is_file().then_some(target.len());
                e.mtime = target.modified().ok().map(millis);
            }
            Ok(Some(e))
        })
        .await
    }

    async fn mkdir(&self, p: &str) -> Result<()> {
        Ok(tokio::fs::create_dir(native(p)).await?)
    }

    async fn remove_file(&self, p: &str) -> Result<()> {
        let p = p.to_string();
        blocking(move || {
            let n = native(&p);
            // A link to a folder is removed with remove_dir on Windows.
            let meta = std::fs::symlink_metadata(&n)?;
            if meta.file_type().is_symlink() && cfg!(windows) && std::fs::metadata(&n).is_ok_and(|t| t.is_dir()) {
                return Ok(std::fs::remove_dir(n)?);
            }
            Ok(std::fs::remove_file(n)?)
        })
        .await
    }

    async fn remove_dir(&self, p: &str) -> Result<()> {
        Ok(tokio::fs::remove_dir(native(p)).await?)
    }

    async fn rename(&self, from: &str, to: &str, replace: bool) -> Result<()> {
        // Changing only the case of a name is allowed even though "to" exists.
        let same = if crate::platform::FOLDS_CASE { from.eq_ignore_ascii_case(to) } else { from == to };
        if !replace && !same && tokio::fs::symlink_metadata(native(to)).await.is_ok() {
            return Err(AppError::new(ErrorKind::AlreadyExists, format!("“{}” already exists.", path::name(to))));
        }
        Ok(tokio::fs::rename(native(from), native(to)).await?)
    }

    async fn read(&self, p: &str, offset: u64, len: Option<u64>) -> Result<ByteStream> {
        let mut file = tokio::fs::File::open(native(p)).await?;
        if offset > 0 {
            file.seek(std::io::SeekFrom::Start(offset)).await?;
        }
        let reader = file.take(len.unwrap_or(u64::MAX));
        Ok(tokio_util::io::ReaderStream::with_capacity(reader, CHUNK).map(|r| r.map_err(AppError::from)).boxed())
    }

    async fn open_write(&self, p: &str, resume: Option<Checkpoint>, meta: WriteMeta) -> Result<OpenedWriter> {
        let want = resume.map_or(0, |c| c.offset);
        let mut opts = tokio::fs::OpenOptions::new();
        opts.write(true).create(true).truncate(want == 0);
        let mut file = opts.open(native(p)).await?;
        let start = want.min(file.metadata().await?.len());
        file.set_len(start).await?;
        file.seek(std::io::SeekFrom::Start(start)).await?;
        let _ = meta;
        Ok(OpenedWriter { writer: Box::new(LocalWriter { file, synced: start, written: start }), start })
    }

    async fn set_mtime(&self, p: &str, mtime_ms: i64) -> Result<()> {
        let p = p.to_string();
        blocking(move || {
            let t = if mtime_ms >= 0 {
                UNIX_EPOCH + Duration::from_millis(mtime_ms as u64)
            } else {
                UNIX_EPOCH - Duration::from_millis(mtime_ms.unsigned_abs())
            };
            let file = std::fs::OpenOptions::new().write(true).open(native(&p))?;
            Ok(file.set_modified(t)?)
        })
        .await
    }
}

struct LocalWriter {
    file: tokio::fs::File,
    synced: u64,
    written: u64,
}

/// Flush to the disk this often, so a power cut loses little and a checkpoint is true.
const SYNC_EVERY: u64 = 32 * 1024 * 1024;

#[async_trait]
impl RemoteWriter for LocalWriter {
    async fn write(&mut self, chunk: Bytes) -> Result<()> {
        self.file.write_all(&chunk).await?;
        self.written += chunk.len() as u64;
        if self.written - self.synced >= SYNC_EVERY {
            self.file.flush().await?;
            self.file.sync_data().await?;
            self.synced = self.written;
        }
        Ok(())
    }
    fn checkpoint(&mut self) -> Checkpoint {
        Checkpoint { offset: self.synced, state: None }
    }
    async fn suspend(mut self: Box<Self>) -> Result<Checkpoint> {
        self.file.flush().await?;
        self.file.sync_data().await?;
        Ok(Checkpoint { offset: self.written, state: None })
    }
    async fn finish(mut self: Box<Self>) -> Result<()> {
        self.file.flush().await?;
        self.file.sync_all().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[tokio::test]
    async fn the_root_is_a_folder_and_backslashes_are_letters() {
        assert!(LocalRemote.list("/").await.unwrap().iter().any(|e| e.path == "/usr"));
        let t = tempfile::tempdir().unwrap();
        let dir = from_native(t.path()).unwrap();
        std::fs::write(t.path().join("a\\b.txt"), b"x").unwrap();
        let all = LocalRemote.list(&dir).await.unwrap();
        assert_eq!((all.len(), all[0].name.as_str()), (1, "a\\b.txt"));
        LocalRemote.remove_file(&all[0].path).await.unwrap();
        assert!(LocalRemote.list(&dir).await.unwrap().is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn windows_hidden_files_are_marked() {
        let t = tempfile::tempdir().unwrap();
        for n in ["seen.txt", "unseen.txt"] {
            std::fs::write(t.path().join(n), b"x").unwrap();
        }
        assert!(std::process::Command::new("attrib").arg("+h").arg(t.path().join("unseen.txt")).status().unwrap().success());
        let all = list_blocking(&from_native(t.path()).unwrap()).unwrap();
        let hidden: Vec<_> = all.iter().filter(|e| e.hidden).map(|e| e.name.as_str()).collect();
        assert_eq!((all.len(), hidden), (2, vec!["unseen.txt"]));
    }
}
