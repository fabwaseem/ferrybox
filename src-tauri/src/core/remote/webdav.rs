// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use super::*;
use futures::TryStreamExt;
use opendal::Operator;
use percent_encoding::{AsciiSet, CONTROLS, utf8_percent_encode};
use tokio::sync::mpsc;

#[derive(Clone)]
pub struct DavConfig {
    pub url: String,
    pub user: String,
    pub password: String,
    pub max_parallel: usize,
}

pub struct DavRemote {
    cfg: DavConfig,
    op: Operator,
    http: reqwest::Client,
}

/// Characters that must be escaped inside a URL path.
pub const PATH: &AsciiSet = &CONTROLS
    .add(b' ').add(b'"').add(b'#').add(b'<').add(b'>').add(b'?').add(b'`').add(b'{').add(b'}').add(b'%')
    .add(b'[').add(b']').add(b'\\').add(b'^').add(b'|').add(b'+').add(b'&').add(b'=').add(b';').add(b'@')
    .add(b':').add(b'$').add(b',').add(b'!').add(b'\'').add(b'(').add(b')').add(b'*');

pub fn key(p: &str) -> &str {
    let k = p.trim_start_matches('/');
    if k.is_empty() { "/" } else { k }
}
pub fn dir_key(p: &str) -> String {
    let k = p.trim_matches('/');
    if k.is_empty() { "/".into() } else { format!("{k}/") }
}

pub fn dal_err(e: opendal::Error, p: &str) -> AppError {
    use opendal::ErrorKind as K;
    let text = e.to_string();
    match e.kind() {
        K::NotFound => AppError::not_found(p),
        K::PermissionDenied => {
            let signin = ["401", "InvalidAccessKeyId", "SignatureDoesNotMatch", "ExpiredToken"].iter().any(|s| text.contains(s));
            if signin {
                AppError::new(ErrorKind::AuthFailed, "The server did not accept your sign-in.")
                    .hint("Check the user name and password, or the access key and secret.")
            } else {
                AppError::new(ErrorKind::PermissionDenied, format!("The server refused access to “{p}”."))
                    .hint("Your account or key may not be allowed to do this.")
            }
        }
        K::Unsupported => AppError::unsupported("that operation"),
        K::AlreadyExists => AppError::new(ErrorKind::AlreadyExists, format!("“{}” already exists.", path::name(p))),
        K::RateLimited => AppError::network("The server asked Ferrybox to slow down."),
        K::ConfigInvalid => AppError::new(ErrorKind::Invalid, "The address or region of this site is not valid.")
            .hint("Check them in the site's settings."),
        _ if text.contains("NoSuchBucket") => AppError::new(ErrorKind::NotFound, "That bucket does not exist.")
            .hint("Check the bucket name and region in the site's settings."),
        _ if text.contains("PermanentRedirect") || text.contains("AuthorizationHeaderMalformed") => {
            AppError::new(ErrorKind::Invalid, "This bucket is in a different region.").hint("Change the region in the site's settings.")
        }
        _ if e.is_temporary() || text.contains("send") => AppError::network("The server could not be reached."),
        _ => {
            tracing::warn!(error = %text, "storage error");
            AppError::new(ErrorKind::Internal, format!("The server could not finish the request for “{p}”."))
                .hint("Try again. If it keeps failing, check the server's own log.")
        }
    }
}

pub fn http_err(e: reqwest::Error) -> AppError {
    if e.is_timeout() {
        AppError::new(ErrorKind::Timeout, "The server took too long to answer.").hint("Try again in a moment.")
    } else {
        AppError::network("The connection to the server failed.")
    }
}

pub fn dal_entry(prefix: &str, p: &str, m: &opendal::Metadata) -> Entry {
    let full = path::join(if prefix.is_empty() { "/" } else { prefix }, p.trim_matches('/'));
    let mut e = Entry::new(&full, if m.is_dir() { EntryKind::Dir } else { EntryKind::File });
    if m.is_file() {
        e.size = Some(m.content_length());
    }
    e.mtime = m.last_modified().map(|t| {
        let t: std::time::SystemTime = t.into();
        t.duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
    });
    e.etag = m.etag().map(str::to_string);
    e
}

/// Shared by WebDAV and S3.
pub async fn dal_list(op: &Operator, prefix: &str, dir: &str) -> Result<Vec<Entry>> {
    let k = dir_key(dir);
    let all = op.list(&k).await.map_err(|e| dal_err(e, dir))?;
    Ok(all
        .iter()
        .filter(|e| e.path().trim_matches('/') != k.trim_matches('/') && !e.name().trim_matches('/').is_empty())
        .map(|e| dal_entry(prefix, e.path(), e.metadata()))
        .collect())
}

pub async fn dal_read(op: &Operator, p: &str, offset: u64, len: Option<u64>) -> Result<ByteStream> {
    let shown = p.to_string();
    let reader = op.reader(key(p)).await.map_err(|e| dal_err(e, p))?;
    let stream = match len {
        Some(l) => reader.into_bytes_stream(offset..offset.saturating_add(l)).await,
        None => reader.into_bytes_stream(offset..).await,
    }
    .map_err(|e| dal_err(e, p))?;
    Ok(Box::pin(stream.map_err(move |e| {
        // The stream speaks io::Error; the real reason is usually inside.
        match e.kind() {
            std::io::ErrorKind::NotFound => AppError::not_found(&shown),
            std::io::ErrorKind::PermissionDenied => {
                AppError::new(ErrorKind::PermissionDenied, format!("The server refused access to “{shown}”."))
            }
            _ => AppError::network("The connection was lost while downloading."),
        }
    })))
}

impl DavRemote {
    pub async fn connect(cfg: DavConfig) -> Result<Self> {
        let url = reqwest::Url::parse(&cfg.url)
            .ok()
            .filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
            .ok_or_else(|| AppError::invalid("That WebDAV address is not valid.").hint("It should look like https://example.com/dav."))?;
        let mut b = opendal::services::Webdav::default().endpoint(url.as_str().trim_end_matches('/'));
        if !cfg.user.is_empty() {
            b = b.username(&cfg.user).password(&cfg.password);
        }
        opendal::install_default();
        let op = Operator::new(b)
            .map_err(|e| dal_err(e, "/"))?
            .layer(opendal::layers::TimeoutLayer::new())
            .layer(opendal::layers::RetryLayer::new().with_max_times(2));
        let http = reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(20))
            .read_timeout(std::time::Duration::from_secs(120))
            .build()
            .map_err(http_err)?;
        let me = Self { cfg, op, http };
        me.list("/").await?;
        Ok(me)
    }

    fn url(&self, p: &str) -> String {
        format!("{}{}", self.cfg.url.trim_end_matches('/'), utf8_percent_encode(p, PATH))
    }
}

#[async_trait]
impl Remote for DavRemote {
    fn caps(&self) -> Caps {
        Caps {
            // WebDAV has no way to continue a partial upload.
            resume_upload: false,
            temp_rename: true,
            atomic_replace: true,
            chmod: false,
            set_mtime: false,
            presign: false,
            object_metadata: false,
            mtime_slack_ms: 1000,
            max_parallel: self.cfg.max_parallel,
        }
    }
    async fn home(&self) -> Result<String> {
        Ok("/".into())
    }
    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        dal_list(&self.op, "", dir).await
    }
    async fn stat(&self, p: &str) -> Result<Option<Entry>> {
        if path::is_root(p) {
            return Ok(Some(Entry::new("/", EntryKind::Dir)));
        }
        match self.op.stat(key(p)).await {
            Ok(m) => Ok(Some(dal_entry("", p, &m))),
            Err(e) if e.kind() == opendal::ErrorKind::NotFound => match self.op.stat(&dir_key(p)).await {
                Ok(m) => Ok(Some(dal_entry("", p, &m))),
                Err(e) if e.kind() == opendal::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(dal_err(e, p)),
            },
            Err(e) => Err(dal_err(e, p)),
        }
    }
    async fn mkdir(&self, p: &str) -> Result<()> {
        self.op.create_dir(&dir_key(p)).await.map_err(|e| dal_err(e, p))
    }
    async fn remove_file(&self, p: &str) -> Result<()> {
        self.op.delete(key(p)).await.map_err(|e| dal_err(e, p))
    }
    async fn remove_dir(&self, p: &str) -> Result<()> {
        // DELETE on a collection removes everything in it, so check it is empty.
        if !self.list(p).await?.is_empty() {
            return Err(AppError::new(ErrorKind::Conflict, format!("“{p}” is not empty.")));
        }
        self.op.delete(&dir_key(p)).await.map_err(|e| dal_err(e, p))
    }
    async fn rename(&self, from: &str, to: &str, replace: bool) -> Result<()> {
        // Sent directly so that Overwrite says exactly what we mean.
        let method = reqwest::Method::from_bytes(b"MOVE").map_err(|_| AppError::internal("Bad method"))?;
        let mut req = self
            .http
            .request(method, self.url(from))
            .header("Destination", self.url(to))
            .header("Overwrite", if replace { "T" } else { "F" });
        if !self.cfg.user.is_empty() {
            req = req.basic_auth(&self.cfg.user, Some(&self.cfg.password));
        }
        let status = req.send().await.map_err(http_err)?.status();
        if status == 412 {
            return Err(AppError::new(ErrorKind::AlreadyExists, format!("“{}” already exists.", path::name(to))));
        }
        put_status(status, from)
    }
    async fn read(&self, p: &str, offset: u64, len: Option<u64>) -> Result<ByteStream> {
        dal_read(&self.op, p, offset, len).await
    }

    async fn open_write(&self, p: &str, _resume: Option<Checkpoint>, meta: WriteMeta) -> Result<OpenedWriter> {
        // OpenDAL holds a whole WebDAV upload in memory, so stream the PUT here.
        let (tx, rx) = mpsc::channel::<std::io::Result<Bytes>>(4);
        let body = futures::stream::unfold(rx, |mut rx| async move { rx.recv().await.map(|b| (b, rx)) });
        let mut req = self
            .http
            .put(self.url(p))
            .header("Content-Length", meta.size)
            .header("Content-Type", meta.content_type.unwrap_or_else(|| "application/octet-stream".into()))
            .body(reqwest::Body::wrap_stream(body));
        if !self.cfg.user.is_empty() {
            req = req.basic_auth(&self.cfg.user, Some(&self.cfg.password));
        }
        let shown = p.to_string();
        let task = tokio::spawn(async move { put_status(req.send().await.map_err(http_err)?.status(), &shown) });
        Ok(OpenedWriter { writer: Box::new(DavWriter { tx: Some(tx), task }), start: 0 })
    }
}

fn put_status(status: reqwest::StatusCode, p: &str) -> Result<()> {
    match status.as_u16() {
        200..=299 => Ok(()),
        401 => Err(AppError::new(ErrorKind::AuthFailed, "The server did not accept your sign-in.")),
        403 | 405 | 423 => Err(AppError::new(ErrorKind::PermissionDenied, format!("The server refused to change “{p}”."))
            .hint("It may be read-only or locked by someone else.")),
        404 | 409 => Err(AppError::not_found(&path::parent(p))),
        413 => Err(AppError::new(ErrorKind::Unsupported, "The server does not accept files this large.")),
        507 => Err(AppError::new(ErrorKind::NoSpace, "The server has no space left.").hint("Free some space there, then retry.")),
        500..=599 => Err(AppError::network(format!("The server had a problem (status {status})."))),
        _ => Err(AppError::new(ErrorKind::Internal, format!("The server refused “{p}” (status {status}).")))
    }
}

struct DavWriter {
    tx: Option<mpsc::Sender<std::io::Result<Bytes>>>,
    task: tokio::task::JoinHandle<Result<()>>,
}

impl DavWriter {
    async fn result(&mut self) -> Result<()> {
        self.tx = None;
        (&mut self.task).await.map_err(|e| AppError::internal(format!("The upload stopped unexpectedly: {e}")))?
    }
}

#[async_trait]
impl RemoteWriter for DavWriter {
    async fn write(&mut self, chunk: Bytes) -> Result<()> {
        let sent = match &self.tx {
            Some(tx) => tx.send(Ok(chunk)).await.is_ok(),
            None => false,
        };
        if sent {
            return Ok(());
        }
        // The request ended early; its answer says why.
        self.result().await?;
        Err(AppError::network("The server ended the upload early."))
    }
    fn checkpoint(&mut self) -> Checkpoint {
        Checkpoint::default()
    }
    async fn suspend(self: Box<Self>) -> Result<Checkpoint> {
        self.task.abort();
        Ok(Checkpoint::default())
    }
    async fn finish(mut self: Box<Self>) -> Result<()> {
        self.result().await
    }
}

impl Drop for DavWriter {
    fn drop(&mut self) {
        // Without this a half-sent body would be closed as if it were complete.
        self.task.abort();
    }
}
