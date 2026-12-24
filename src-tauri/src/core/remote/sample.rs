// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! The practice site: a folder on this PC that behaves like a slow server, so
//! people can try transfers, editing and sync without an account.

use super::local::{LocalRemote, native};
use super::*;
use futures::StreamExt;
use std::time::Duration;

pub struct SampleRemote {
    root: String,
}

/// Slow enough that a transfer can be watched.
const BYTES_PER_SECOND: f64 = 6.0 * 1024.0 * 1024.0;
const DELAY: Duration = Duration::from_millis(40);

async fn as_if_sent(bytes: usize) {
    tokio::time::sleep(Duration::from_secs_f64(bytes as f64 / BYTES_PER_SECOND)).await;
}

impl SampleRemote {
    pub fn new(root: String) -> Self {
        Self { root }
    }
    fn real(&self, p: &str) -> Result<String> {
        let mut out = self.root.clone();
        for part in p.split('/').filter(|s| !s.is_empty()) {
            path::check_local_name(part)?;
            out = path::join(&out, part);
        }
        Ok(out)
    }
    fn shown(&self, mut e: Entry) -> Entry {
        e.path = format!("/{}", path::relative(&self.root, &e.path).unwrap_or_default());
        e.name = path::name(&e.path).into();
        e
    }
}

struct SlowWriter(Box<dyn RemoteWriter>);

#[async_trait]
impl RemoteWriter for SlowWriter {
    async fn write(&mut self, chunk: Bytes) -> Result<()> {
        as_if_sent(chunk.len()).await;
        self.0.write(chunk).await
    }
    fn checkpoint(&mut self) -> Checkpoint {
        self.0.checkpoint()
    }
    async fn suspend(self: Box<Self>) -> Result<Checkpoint> {
        self.0.suspend().await
    }
    async fn finish(self: Box<Self>) -> Result<()> {
        self.0.finish().await
    }
}

#[async_trait]
impl Remote for SampleRemote {
    fn caps(&self) -> Caps {
        Caps { max_parallel: 3, ..LocalRemote.caps() }
    }
    async fn home(&self) -> Result<String> {
        Ok("/".into())
    }
    async fn list(&self, p: &str) -> Result<Vec<Entry>> {
        tokio::time::sleep(DELAY).await;
        Ok(LocalRemote.list(&self.real(p)?).await?.into_iter().map(|e| self.shown(e)).collect())
    }
    async fn stat(&self, p: &str) -> Result<Option<Entry>> {
        Ok(LocalRemote.stat(&self.real(p)?).await?.map(|e| self.shown(e)))
    }
    async fn mkdir(&self, p: &str) -> Result<()> {
        LocalRemote.mkdir(&self.real(p)?).await
    }
    async fn remove_file(&self, p: &str) -> Result<()> {
        LocalRemote.remove_file(&self.real(p)?).await
    }
    async fn remove_dir(&self, p: &str) -> Result<()> {
        LocalRemote.remove_dir(&self.real(p)?).await
    }
    async fn rename(&self, from: &str, to: &str, replace: bool) -> Result<()> {
        LocalRemote.rename(&self.real(from)?, &self.real(to)?, replace).await
    }
    async fn read(&self, p: &str, offset: u64, len: Option<u64>) -> Result<ByteStream> {
        let s = LocalRemote.read(&self.real(p)?, offset, len).await?;
        Ok(s.then(|b| async move {
            if let Ok(b) = &b {
                as_if_sent(b.len()).await;
            }
            b
        })
        .boxed())
    }
    async fn open_write(&self, p: &str, resume: Option<Checkpoint>, meta: WriteMeta) -> Result<OpenedWriter> {
        let w = LocalRemote.open_write(&self.real(p)?, resume, meta).await?;
        Ok(OpenedWriter { writer: Box::new(SlowWriter(w.writer)), start: w.start })
    }
    async fn set_mtime(&self, p: &str, t: i64) -> Result<()> {
        LocalRemote.set_mtime(&self.real(p)?, t).await
    }
}

/// Fill the folder once. Existing files are left alone.
pub fn create(root: &str) -> Result<()> {
    let base = native(root);
    if base.exists() {
        return Ok(());
    }
    let put = |rel: &str, data: &[u8]| -> Result<()> {
        let p = base.join(rel);
        if let Some(dir) = p.parent() {
            std::fs::create_dir_all(dir)?;
        }
        Ok(std::fs::write(p, data)?)
    };
    put("public/index.html", include_bytes!("../../../sample/index.html"))?;
    put("public/css/site.css", include_bytes!("../../../sample/site.css"))?;
    put("public/js/menu.js", include_bytes!("../../../sample/menu.js"))?;
    put("public/images/harbour.svg", include_bytes!("../../../sample/harbour.svg"))?;
    put("public/images/boat.svg", include_bytes!("../../../sample/boat.svg"))?;
    put("config/redirects.json", include_bytes!("../../../sample/redirects.json"))?;
    put("read-me-first.txt", include_bytes!("../../../sample/read-me-first.txt"))?;
    // Something large enough to pause and resume.
    let mut x = 0x2545_f491_4f6c_dd1d_u64;
    let big: Vec<u8> = (0..48 * 1024 * 1024 / 8)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x.to_le_bytes()
        })
        .collect();
    for n in 1..=3 {
        put(&format!("backups/practice-{n}.bin"), &big[..big.len() / n])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stays_inside_its_folder() {
        let d = tempfile::tempdir().unwrap();
        let root = local::from_native(&d.path().join("site")).unwrap();
        create(&root).unwrap();
        let s = SampleRemote::new(root);
        let names: Vec<_> = s.list("/").await.unwrap().into_iter().map(|e| e.path).collect();
        assert!(names.contains(&"/public".to_string()) && names.contains(&"/read-me-first.txt".to_string()));
        assert_eq!(s.stat("/public/index.html").await.unwrap().unwrap().path, "/public/index.html");
        for p in ["/../x", "/public/../../x"] {
            assert!(s.stat(p).await.is_err(), "{p}");
        }
        for p in ["/a:b", "/C:"] {
            assert_eq!(s.stat(p).await.is_err(), cfg!(windows), "{p}");
        }
    }
}
