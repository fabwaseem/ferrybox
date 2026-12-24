// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! S3 and everything that speaks its language.
//!
//! OpenDAL does the listing, reading, copying, deleting and link signing. It hides
//! the multipart upload id though, and that is exactly what a transfer needs to
//! continue after a restart. So uploads, storage classes and metadata are signed
//! requests made here.

use super::webdav::{PATH, dal_entry, dal_err, dal_list, dal_read, dir_key, http_err, key};
use super::*;
use base64::Engine;
use futures::StreamExt;
use futures::stream::FuturesOrdered;
use md5::{Digest, Md5};
use opendal::Operator;
use percent_encoding::utf8_percent_encode;
use reqsign::aws::{Credential, RequestSigner, StaticCredentialProvider};
use reqsign::{Context, Signer};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

#[derive(Clone)]
pub struct S3Config {
    /// Empty for AWS itself.
    pub endpoint: String,
    pub region: String,
    /// Empty shows all buckets as folders.
    pub bucket: String,
    pub access_key: String,
    pub secret_key: String,
    pub path_style: bool,
    pub max_parallel: usize,
}

struct Inner {
    cfg: S3Config,
    http: reqwest::Client,
    signer: Signer<Credential>,
}

pub struct S3Remote {
    inner: Arc<Inner>,
    ops: Mutex<HashMap<String, Operator>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ObjectInfo {
    pub content_type: Option<String>,
    pub cache_control: Option<String>,
    pub content_disposition: Option<String>,
    pub content_encoding: Option<String>,
    pub content_language: Option<String>,
    pub storage_class: Option<String>,
    pub encryption: Option<String>,
    pub version_id: Option<String>,
    pub etag: Option<String>,
    pub size: u64,
    pub user: BTreeMap<String, String>,
}

const MIN_PART: u64 = 8 * 1024 * 1024;
const MAX_PARTS: u64 = 9_500;
const PARTS_IN_FLIGHT: usize = 3;
/// CopyObject refuses anything larger.
const COPY_LIMIT: u64 = 5 * 1024 * 1024 * 1024;

fn part_size(total: u64) -> u64 {
    // Whole mebibytes, so the size is the same however it is computed later.
    let mib = 1024 * 1024;
    total.div_ceil(MAX_PARTS).div_ceil(mib).max(MIN_PART / mib) * mib
}

fn xml_text(xml: &str, tag: &str) -> Option<String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut inside = false;
    let mut out = String::new();
    loop {
        use quick_xml::events::Event as E;
        match reader.read_event() {
            Ok(E::Start(e)) if e.local_name().as_ref() == tag => inside = true,
            Ok(E::Text(t)) if inside => out.push_str(&t),
            Ok(E::GeneralRef(r)) if inside => {
                if let Ok(Some(c)) = r.resolve_char_ref() {
                    out.push(c);
                } else {
                    out.push_str(quick_xml::escape::resolve_predefined_entity(&r)?);
                }
            }
            Ok(E::End(e)) if inside && e.local_name().as_ref() == tag => return Some(out),
            Ok(E::Eof) | Err(_) => return None,
            _ => {}
        }
    }
}

/// The text of every `<tag>` directly or indirectly inside each `<item>`.
fn xml_items(xml: &str, item: &str, tags: &[&str]) -> Vec<Vec<Option<String>>> {
    let (open, close) = (format!("<{item}>"), format!("</{item}>"));
    xml.split(open.as_str())
        .skip(1)
        .filter_map(|s| s.split(close.as_str()).next())
        .map(|s| tags.iter().map(|t| xml_text(&format!("<r>{s}</r>"), t)).collect())
        .collect()
}

fn s3_error(status: reqwest::StatusCode, body: &str, p: &str) -> AppError {
    let code = xml_text(body, "Code").unwrap_or_default();
    let message = xml_text(body, "Message").unwrap_or_default();
    match code.as_str() {
        "InvalidAccessKeyId" | "SignatureDoesNotMatch" | "ExpiredToken" | "InvalidToken" => {
            AppError::new(ErrorKind::AuthFailed, "The server did not accept your access key.")
                .hint("Check the access key, the secret and your PC's clock.")
        }
        "RequestTimeTooSkewed" => AppError::new(ErrorKind::AuthFailed, "Your PC's clock is too far off for a signed request.")
            .hint("Turn on automatic time in the system settings, then try again."),
        "AccessDenied" | "AllAccessDisabled" => {
            AppError::new(ErrorKind::PermissionDenied, format!("Your key is not allowed to change “{p}”."))
                .hint("Ask for the missing permission, or use another key.")
        }
        "NoSuchBucket" => AppError::new(ErrorKind::NotFound, "That bucket does not exist.").hint("Check its name and region."),
        "NoSuchKey" => AppError::not_found(p),
        "NoSuchUpload" => AppError::new(ErrorKind::SourceChanged, "The server has forgotten the unfinished upload."),
        "InvalidStorageClass" => AppError::new(ErrorKind::Unsupported, "This server does not have that storage class."),
        "PermanentRedirect" | "AuthorizationHeaderMalformed" => {
            AppError::new(ErrorKind::Invalid, "This bucket is in a different region.").hint("Change the region in the site's settings.")
        }
        "SlowDown" | "RequestTimeout" | "InternalError" | "ServiceUnavailable" => AppError::network("The server is busy."),
        "BadDigest" => AppError::new(ErrorKind::VerifyFailed, "The data was damaged on the way. Nothing was stored."),
        _ => match status.as_u16() {
            404 => AppError::not_found(p),
            401 | 403 => AppError::new(ErrorKind::PermissionDenied, format!("The server refused access to “{p}”."))
                .hint("Check what your key is allowed to do."),
            501 => AppError::unsupported("that operation"),
            500..=599 | 429 => AppError::network("The server is busy."),
            _ => AppError::new(
                ErrorKind::Internal,
                if message.is_empty() { format!("The server refused the request (status {status}).") } else { format!("The server refused the request: {message}") },
            ),
        },
    }
}

fn md5_b64(data: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(Md5::digest(data))
}

impl Inner {
    fn base(&self) -> String {
        if self.cfg.endpoint.is_empty() {
            format!("https://s3.{}.amazonaws.com", self.cfg.region)
        } else {
            self.cfg.endpoint.trim_end_matches('/').to_string()
        }
    }

    fn url(&self, bucket: &str, k: &str, query: &str) -> String {
        let base = self.base();
        let k = utf8_percent_encode(k, PATH);
        let mut url = if bucket.is_empty() {
            format!("{base}/")
        } else if self.cfg.path_style {
            format!("{base}/{bucket}/{k}")
        } else {
            let (scheme, host) = base.split_once("://").unwrap_or(("https", &base));
            format!("{scheme}://{bucket}.{host}/{k}")
        };
        if !query.is_empty() {
            url.push('?');
            url.push_str(query);
        }
        url
    }

    async fn send(
        &self,
        method: http::Method,
        url: String,
        headers: &[(String, String)],
        body: Bytes,
        p: &str,
    ) -> Result<(http::HeaderMap, String)> {
        let bad = |_| AppError::invalid("Some of these values cannot be sent to the server.").hint("Use plain letters, digits and dashes.");
        let mut attempt = 0;
        loop {
            attempt += 1;
            let mut req = http::Request::builder().method(method.clone()).uri(&url).header("x-amz-content-sha256", "UNSIGNED-PAYLOAD");
            for (k, v) in headers {
                req = req.header(k, http::HeaderValue::from_str(v).map_err(|_| bad(()))?);
            }
            let (mut parts, ()) = req.body(()).map_err(|_| bad(()))?.into_parts();
            self.signer
                .sign(&mut parts, None)
                .await
                .map_err(|e| AppError::internal(format!("The request could not be signed: {e}")))?;
            // An empty body goes out without a length, and some servers insist on one.
            if body.is_empty() && matches!(parts.method, http::Method::PUT | http::Method::POST) {
                parts.headers.insert(http::header::CONTENT_LENGTH, http::HeaderValue::from_static("0"));
            }
            let result = self
                .http
                .request(parts.method, parts.uri.to_string())
                .headers(parts.headers)
                .body(body.clone())
                .send()
                .await;
            let error = match result {
                Ok(r) => {
                    let (status, head) = (r.status(), r.headers().clone());
                    match r.text().await {
                        // A failed CompleteMultipartUpload can arrive with status 200.
                        Ok(text) if status.is_success() && !text.contains("<Error>") => return Ok((head, text)),
                        Ok(text) => s3_error(status, &text, p),
                        Err(e) => http_err(e),
                    }
                }
                Err(e) => http_err(e),
            };
            if attempt >= 4 || !error.is_connection() {
                return Err(error);
            }
            tokio::time::sleep(Duration::from_millis(300 << attempt)).await;
        }
    }
}

impl S3Remote {
    pub async fn connect(cfg: S3Config) -> Result<Self> {
        if !cfg.endpoint.is_empty() {
            reqwest::Url::parse(&cfg.endpoint)
                .ok()
                .filter(|u| matches!(u.scheme(), "http" | "https") && u.host_str().is_some())
                .ok_or_else(|| AppError::invalid("That endpoint is not valid.").hint("It should look like https://s3.example.com."))?;
        }
        let http = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(20))
            .read_timeout(Duration::from_secs(120))
            .build()
            .map_err(http_err)?;
        let ctx = Context::new().with_crypto(reqsign::RustCryptoProvider::new());
        let signer = Signer::new(
            ctx,
            StaticCredentialProvider::new(&cfg.access_key, &cfg.secret_key),
            RequestSigner::new("s3", if cfg.region.is_empty() { "us-east-1" } else { &cfg.region }),
        );
        let me = Self { inner: Arc::new(Inner { cfg, http, signer }), ops: Mutex::default() };
        me.list("/").await?;
        Ok(me)
    }

    /// `/bucket/key` when browsing all buckets, `/key` when tied to one.
    fn split<'a>(&'a self, p: &'a str) -> (&'a str, &'a str, &'a str) {
        let fixed = self.inner.cfg.bucket.as_str();
        if !fixed.is_empty() {
            return (fixed, p, "");
        }
        let t = p.trim_start_matches('/');
        let (bucket, _) = t.split_once('/').unwrap_or((t, ""));
        let prefix = &p[..(p.len() - t.len() + bucket.len())];
        (bucket, &p[prefix.len()..], prefix)
    }

    fn op(&self, bucket: &str) -> Result<Operator> {
        let mut ops = self.ops.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(op) = ops.get(bucket) {
            return Ok(op.clone());
        }
        let cfg = &self.inner.cfg;
        // Only the keys typed into Ferrybox: never the user's own AWS profile.
        let mut b = opendal::services::S3::default()
            .bucket(bucket)
            .region(if cfg.region.is_empty() { "us-east-1" } else { &cfg.region })
            .access_key_id(&cfg.access_key)
            .secret_access_key(&cfg.secret_key)
            .endpoint(&self.inner.base())
            .disable_config_load()
            .disable_ec2_metadata();
        if !cfg.path_style {
            b = b.enable_virtual_host_style();
        }
        opendal::install_default();
        let op = Operator::new(b)
            .map_err(|e| dal_err(e, bucket))?
            .layer(opendal::layers::TimeoutLayer::new())
            .layer(opendal::layers::RetryLayer::new().with_max_times(3));
        ops.insert(bucket.to_string(), op.clone());
        Ok(op)
    }

    async fn buckets(&self) -> Result<Vec<Entry>> {
        let (_, xml) = self.inner.send(http::Method::GET, self.inner.url("", "", ""), &[], Bytes::new(), "/").await.map_err(|e| {
            if e.kind == ErrorKind::PermissionDenied {
                AppError::new(ErrorKind::PermissionDenied, "This key may not list buckets.")
                    .hint("Enter the bucket name in the site's settings.")
            } else {
                e
            }
        })?;
        Ok(xml_items(&xml, "Bucket", &["Name", "CreationDate"])
            .into_iter()
            .filter_map(|mut v| {
                let mut e = Entry::new(&format!("/{}", v[0].take()?), EntryKind::Dir);
                e.mtime = v[1].take().and_then(|d| chrono::DateTime::parse_from_rfc3339(&d).ok()).map(|d| d.timestamp_millis());
                Some(e)
            })
            .collect())
    }

    pub async fn info(&self, p: &str) -> Result<ObjectInfo> {
        let (bucket, k, _) = self.split(p);
        let (h, _) = self.inner.send(http::Method::HEAD, self.inner.url(bucket, key(k), ""), &[], Bytes::new(), p).await?;
        let get = |n: &str| h.get(n).and_then(|v| v.to_str().ok()).map(str::to_string);
        Ok(ObjectInfo {
            content_type: get("content-type"),
            cache_control: get("cache-control"),
            content_disposition: get("content-disposition"),
            content_encoding: get("content-encoding"),
            content_language: get("content-language"),
            // S3 leaves the header out for the default class.
            storage_class: get("x-amz-storage-class").or_else(|| Some("STANDARD".into())),
            encryption: get("x-amz-server-side-encryption"),
            version_id: get("x-amz-version-id"),
            etag: get("etag"),
            size: get("content-length").and_then(|s| s.parse().ok()).unwrap_or(0),
            user: h
                .iter()
                .filter_map(|(k, v)| Some((k.as_str().strip_prefix("x-amz-meta-")?.to_string(), v.to_str().ok()?.to_string())))
                .collect(),
        })
    }

    /// S3 cannot edit an object in place; it is copied onto itself. The `etag` guard
    /// makes that fail if someone replaced the object in the meantime.
    pub async fn update_info(&self, p: &str, info: &ObjectInfo) -> Result<()> {
        if info.size > COPY_LIMIT {
            return Err(AppError::unsupported("changing details of objects over 5 GB"));
        }
        let (bucket, k, _) = self.split(p);
        let mut h: Vec<(String, String)> = vec![
            ("x-amz-copy-source".into(), format!("/{bucket}/{}", utf8_percent_encode(key(k), PATH))),
            ("x-amz-metadata-directive".into(), "REPLACE".into()),
        ];
        let mut add = |k: &str, v: &Option<String>| {
            if let Some(v) = v.as_ref().filter(|v| !v.trim().is_empty()) {
                h.push((k.into(), v.trim().into()));
            }
        };
        add("content-type", &info.content_type);
        add("cache-control", &info.cache_control);
        add("content-disposition", &info.content_disposition);
        add("content-encoding", &info.content_encoding);
        add("content-language", &info.content_language);
        add("x-amz-storage-class", &info.storage_class);
        add("x-amz-copy-source-if-match", &info.etag);
        for (k, v) in &info.user {
            let ok = !k.is_empty() && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
            if !ok {
                return Err(AppError::invalid(format!("“{k}” cannot be used as a metadata name.")).hint("Use letters, digits and dashes."));
            }
            h.push((format!("x-amz-meta-{}", k.to_ascii_lowercase()), v.clone()));
        }
        self.inner.send(http::Method::PUT, self.inner.url(bucket, key(k), ""), &h, Bytes::new(), p).await?;
        Ok(())
    }

    pub async fn presign(&self, p: &str, expires: Duration) -> Result<String> {
        let (bucket, k, _) = self.split(p);
        let r = self.op(bucket)?.presign_read(key(k), expires).await.map_err(|e| dal_err(e, p))?;
        Ok(r.uri().to_string())
    }

    async fn known_parts(&self, bucket: &str, k: &str, id: &str) -> Result<HashMap<u64, String>> {
        let mut out = HashMap::new();
        let mut marker = String::new();
        loop {
            let q = format!("max-parts=1000{marker}&uploadId={}", utf8_percent_encode(id, percent_encoding::NON_ALPHANUMERIC));
            let (_, xml) = self.inner.send(http::Method::GET, self.inner.url(bucket, k, &q), &[], Bytes::new(), k).await?;
            for v in xml_items(&xml, "Part", &["PartNumber", "ETag"]) {
                if let [Some(n), Some(tag)] = &v[..]
                    && let Ok(n) = n.parse()
                {
                    out.insert(n, tag.trim_matches('"').to_string());
                }
            }
            let next = xml_text(&xml, "NextPartNumberMarker").filter(|n| n != "0" && !n.is_empty());
            match next {
                Some(n) if xml_text(&xml, "IsTruncated").as_deref() == Some("true") => marker = format!("&part-number-marker={n}"),
                _ => return Ok(out),
            }
        }
    }
}

#[async_trait]
impl Remote for S3Remote {
    fn caps(&self) -> Caps {
        Caps {
            resume_upload: true,
            // An object only appears once it is complete.
            temp_rename: false,
            atomic_replace: true,
            chmod: false,
            set_mtime: false,
            presign: true,
            object_metadata: true,
            mtime_slack_ms: 1000,
            max_parallel: self.inner.cfg.max_parallel,
        }
    }
    fn as_s3(&self) -> Option<&S3Remote> {
        Some(self)
    }
    async fn home(&self) -> Result<String> {
        Ok("/".into())
    }

    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let (bucket, k, prefix) = self.split(dir);
        if bucket.is_empty() {
            return self.buckets().await;
        }
        dal_list(&self.op(bucket)?, prefix, if k.is_empty() { "/" } else { k }).await
    }

    async fn stat(&self, p: &str) -> Result<Option<Entry>> {
        let (bucket, k, prefix) = self.split(p);
        if path::is_root(p) || path::is_root(k) {
            return Ok(Some(Entry::new(p, EntryKind::Dir)));
        }
        let op = self.op(bucket)?;
        match op.stat(key(k)).await {
            Ok(m) => Ok(Some(dal_entry(prefix, k, &m))),
            Err(e) if e.kind() == opendal::ErrorKind::NotFound => {
                // Folders are only a shared beginning of names.
                let some = op.list_with(&dir_key(k)).limit(1).await.map_err(|e| dal_err(e, p))?;
                Ok((!some.is_empty()).then(|| Entry::new(p, EntryKind::Dir)))
            }
            Err(e) => Err(dal_err(e, p)),
        }
    }

    async fn mkdir(&self, p: &str) -> Result<()> {
        let (bucket, k, _) = self.split(p);
        if k.is_empty() {
            return Err(AppError::unsupported("creating buckets from here").hint("Create the bucket in your provider's console."));
        }
        self.op(bucket)?.create_dir(&dir_key(k)).await.map_err(|e| dal_err(e, p))
    }

    async fn remove_file(&self, p: &str) -> Result<()> {
        let (bucket, k, _) = self.split(p);
        self.op(bucket)?.delete(key(k)).await.map_err(|e| dal_err(e, p))
    }

    async fn remove_dir(&self, p: &str) -> Result<()> {
        let (bucket, k, _) = self.split(p);
        if k.is_empty() {
            return Err(AppError::unsupported("deleting buckets from here").hint("Delete the bucket in your provider's console."));
        }
        // Only the empty marker object, if there is one.
        self.op(bucket)?.delete(&dir_key(k)).await.map_err(|e| dal_err(e, p))
    }

    async fn rename(&self, from: &str, to: &str, replace: bool) -> Result<()> {
        let (bucket, a, _) = self.split(from);
        let (bucket_to, b, _) = self.split(to);
        if bucket != bucket_to || a.is_empty() || b.is_empty() {
            return Err(AppError::unsupported("renaming across buckets").hint("Copy the files instead."));
        }
        if !replace && self.stat(to).await?.is_some() {
            return Err(AppError::new(ErrorKind::AlreadyExists, format!("“{}” already exists.", path::name(to))));
        }
        let op = self.op(bucket)?;
        let is_dir = self.stat(from).await?.ok_or_else(|| AppError::not_found(from))?.kind == EntryKind::Dir;
        if !is_dir {
            op.copy(key(a), key(b)).await.map_err(|e| dal_err(e, from))?;
            return op.delete(key(a)).await.map_err(|e| dal_err(e, from));
        }
        // Copy everything before deleting anything, so a failure loses nothing.
        let (a, b) = (dir_key(a), dir_key(b));
        let all = op.list_with(&a).recursive(true).await.map_err(|e| dal_err(e, from))?;
        for e in &all {
            let target = format!("{b}{}", e.path().strip_prefix(&a).unwrap_or_default());
            if e.metadata().is_dir() {
                op.create_dir(&target).await.map_err(|e| dal_err(e, from))?;
            } else {
                op.copy(e.path(), &target).await.map_err(|e| dal_err(e, from))?;
            }
        }
        for e in all.iter().rev() {
            op.delete(e.path()).await.map_err(|e| dal_err(e, from))?;
        }
        op.delete(&a).await.map_err(|e| dal_err(e, from))
    }

    async fn read(&self, p: &str, offset: u64, len: Option<u64>) -> Result<ByteStream> {
        let (bucket, k, _) = self.split(p);
        dal_read(&self.op(bucket)?, k, offset, len).await
    }

    async fn open_write(&self, p: &str, resume: Option<Checkpoint>, meta: WriteMeta) -> Result<OpenedWriter> {
        let (bucket, k, _) = self.split(p);
        let k = key(k).to_string();
        if k == "/" {
            return Err(AppError::invalid("Files cannot be placed next to buckets.").hint("Open a bucket first."));
        }
        let mut headers = vec![("content-type".to_string(), meta.content_type.clone().unwrap_or_else(|| "application/octet-stream".into()))];
        if let Some(c) = &meta.storage_class {
            headers.push(("x-amz-storage-class".into(), c.clone()));
        }
        let mut w = S3Writer {
            inner: self.inner.clone(),
            bucket: bucket.into(),
            key: k.clone(),
            headers,
            upload: None,
            part_size: part_size(meta.size),
            parts: vec![],
            stored: 0,
            next_part: 1,
            buf: bytes::BytesMut::new(),
            flying: FuturesOrdered::new(),
        };
        if meta.size <= w.part_size {
            return Ok(OpenedWriter { writer: Box::new(w), start: 0 });
        }
        // Continue only with parts the server still has, unchanged.
        if let Some(old) = resume.and_then(|c| c.state).and_then(|s| serde_json::from_value::<UploadState>(s).ok())
            && old.part_size == w.part_size
        {
            match self.known_parts(bucket, &k, &old.upload_id).await {
                Ok(known) => {
                    w.parts = old
                        .parts
                        .into_iter()
                        .enumerate()
                        .take_while(|(i, tag)| known.get(&(*i as u64 + 1)).is_some_and(|t| t == tag))
                        .map(|(_, tag)| tag)
                        .collect();
                    w.upload = Some(old.upload_id);
                    w.stored = (w.parts.len() as u64 * w.part_size).min(meta.size);
                    w.next_part = w.parts.len() as u64 + 1;
                }
                Err(e) if e.is_connection() => return Err(e),
                Err(_) => {}
            }
        }
        if w.upload.is_none() {
            let url = self.inner.url(bucket, &k, "uploads");
            let (_, xml) = self.inner.send(http::Method::POST, url, &w.headers, Bytes::new(), p).await?;
            w.upload = Some(xml_text(&xml, "UploadId").ok_or_else(|| AppError::network("The server did not start the upload."))?);
        }
        let start = w.stored;
        Ok(OpenedWriter { writer: Box::new(w), start })
    }

    async fn discard(&self, p: &str, cp: &Checkpoint) -> Result<()> {
        let Some(st) = cp.state.clone().and_then(|s| serde_json::from_value::<UploadState>(s).ok()) else { return Ok(()) };
        let (bucket, k, _) = self.split(p);
        let q = format!("uploadId={}", utf8_percent_encode(&st.upload_id, percent_encoding::NON_ALPHANUMERIC));
        match self.inner.send(http::Method::DELETE, self.inner.url(bucket, key(k), &q), &[], Bytes::new(), p).await {
            Err(e) if e.is_connection() => Err(e),
            _ => Ok(()),
        }
    }
}

#[derive(Serialize, Deserialize)]
struct UploadState {
    upload_id: String,
    part_size: u64,
    parts: Vec<String>,
}

type Flying = tokio::task::JoinHandle<Result<(String, u64)>>;

struct S3Writer {
    inner: Arc<Inner>,
    bucket: String,
    key: String,
    headers: Vec<(String, String)>,
    /// None while the object is small enough for a single request.
    upload: Option<String>,
    part_size: u64,
    parts: Vec<String>,
    stored: u64,
    next_part: u64,
    buf: bytes::BytesMut,
    flying: FuturesOrdered<Flying>,
}

impl S3Writer {
    async fn settle(&mut self, keep: usize) -> Result<()> {
        while self.flying.len() > keep {
            if let Some(done) = self.flying.next().await {
                let (tag, len) = done.map_err(|e| AppError::internal(format!("An upload task stopped unexpectedly: {e}")))??;
                self.parts.push(tag);
                self.stored += len;
            }
        }
        Ok(())
    }

    async fn launch(&mut self, data: Bytes) -> Result<()> {
        let Some(id) = self.upload.clone() else { return Err(AppError::internal("The upload was not started.")) };
        self.settle(PARTS_IN_FLIGHT - 1).await?;
        let q = format!("partNumber={}&uploadId={}", self.next_part, utf8_percent_encode(&id, percent_encoding::NON_ALPHANUMERIC));
        self.next_part += 1;
        let (inner, url, k) = (self.inner.clone(), self.inner.url(&self.bucket, &self.key, &q), self.key.clone());
        self.flying.push_back(tokio::spawn(async move {
            let len = data.len() as u64;
            // The server checks this and refuses the part if a single bit differs.
            let headers = [("content-md5".to_string(), md5_b64(&data))];
            let (h, _) = inner.send(http::Method::PUT, url, &headers, data, &k).await?;
            let tag = h.get("etag").and_then(|v| v.to_str().ok()).unwrap_or_default().trim_matches('"').to_string();
            Ok((tag, len))
        }));
        Ok(())
    }
}

#[async_trait]
impl RemoteWriter for S3Writer {
    async fn write(&mut self, chunk: Bytes) -> Result<()> {
        self.buf.extend_from_slice(&chunk);
        while self.upload.is_some() && self.buf.len() as u64 >= self.part_size {
            let part = self.buf.split_to(self.part_size as usize).freeze();
            self.launch(part).await?;
        }
        Ok(())
    }

    fn checkpoint(&mut self) -> Checkpoint {
        Checkpoint {
            offset: self.stored,
            state: self.upload.as_ref().and_then(|id| {
                serde_json::to_value(UploadState { upload_id: id.clone(), part_size: self.part_size, parts: self.parts.clone() }).ok()
            }),
        }
    }

    async fn suspend(mut self: Box<Self>) -> Result<Checkpoint> {
        let _ = self.settle(0).await;
        Ok(self.checkpoint())
    }

    async fn finish(mut self: Box<Self>) -> Result<()> {
        let rest = std::mem::take(&mut self.buf).freeze();
        let Some(id) = self.upload.clone() else {
            let mut headers = self.headers.clone();
            headers.push(("content-md5".into(), md5_b64(&rest)));
            let url = self.inner.url(&self.bucket, &self.key, "");
            self.inner.send(http::Method::PUT, url, &headers, rest, &self.key).await?;
            return Ok(());
        };
        if !rest.is_empty() {
            self.launch(rest).await?;
        }
        self.settle(0).await?;
        let mut xml = String::from("<CompleteMultipartUpload>");
        for (i, tag) in self.parts.iter().enumerate() {
            xml.push_str(&format!("<Part><PartNumber>{}</PartNumber><ETag>&quot;{tag}&quot;</ETag></Part>", i + 1));
        }
        xml.push_str("</CompleteMultipartUpload>");
        let q = format!("uploadId={}", utf8_percent_encode(&id, percent_encoding::NON_ALPHANUMERIC));
        let url = self.inner.url(&self.bucket, &self.key, &q);
        self.inner.send(http::Method::POST, url, &[("content-type".into(), "application/xml".into())], xml.into(), &self.key).await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn part_sizes_stay_inside_the_limits() {
        assert_eq!(part_size(1), MIN_PART);
        assert_eq!(part_size(9_500 * MIN_PART), MIN_PART);
        let five_tb = 5 * 1024u64.pow(4);
        assert!(five_tb.div_ceil(part_size(five_tb)) <= 10_000);
        assert_eq!(part_size(five_tb) % (1024 * 1024), 0);
    }

    #[test]
    fn reads_xml() {
        let x = "<R><Part><PartNumber>1</PartNumber><ETag>&quot;ab&quot;</ETag></Part><Part><PartNumber>2</PartNumber></Part></R>";
        assert_eq!(
            xml_items(x, "Part", &["PartNumber", "ETag"]),
            vec![vec![Some("1".into()), Some("\"ab\"".into())], vec![Some("2".into()), None]]
        );
        assert_eq!(xml_text("<Error><Code>NoSuchKey</Code></Error>", "Code").as_deref(), Some("NoSuchKey"));
    }
}
