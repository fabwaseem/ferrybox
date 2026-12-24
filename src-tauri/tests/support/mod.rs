// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Servers that run inside the test process, plus a proxy that can cut
//! connections. They only listen on 127.0.0.1 and only serve the given folder.
#![allow(dead_code)]

use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::broadcast;

pub const USER: &str = "deckhand";
pub const PASSWORD: &str = "harbour-test";
pub const ACCESS_KEY: &str = "FERRYTESTKEY";
pub const SECRET_KEY: &str = "ferry-test-secret";

/// Stops its server when dropped.
pub struct Server {
    pub port: u16,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

async fn listener(port: u16) -> TcpListener {
    TcpListener::bind(("127.0.0.1", port)).await.unwrap()
}

// ---------------------------------------------------------------- SFTP

use russh::keys::{PrivateKey, PublicKey};
use russh::server::{Auth, Msg, Session, VerifiedPublicKey};
use russh::{Channel, ChannelId};
use russh_sftp::protocol::{
    Attrs, Data, File as NamedFile, FileAttributes, Handle, Name, OpenFlags, Packet, SftpHandle, SftpString, Status, StatusCode, Version,
};

/// A folder for one test. Windows cannot delete files that a background task
/// still has open at the end, so what earlier runs left is cleared here.
pub fn scratch(base: &str) -> tempfile::TempDir {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for old in std::fs::read_dir(base).into_iter().flatten().flatten() {
            let age = old.metadata().and_then(|m| m.created()).ok().and_then(|t| t.elapsed().ok());
            if old.file_name().to_string_lossy().starts_with("ferry-test-") && age.is_some_and(|a| a.as_secs() > 300) {
                let _ = std::fs::remove_dir_all(old.path());
            }
        }
    });
    std::fs::create_dir_all(base).unwrap();
    tempfile::Builder::new().prefix("ferry-test-").tempdir_in(base).unwrap()
}

#[derive(Clone)]
pub struct SftpOptions {
    pub posix_rename: bool,
    pub host_key: PrivateKey,
    pub user_key: Option<PublicKey>,
    pub door: Door,
}

/// What happens to someone who has signed in and asks for SFTP.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Door {
    #[default]
    Open,
    Refused,
    /// Accepted and closed at once, as for accounts without a shell.
    Shut,
    LineLost,
}

pub fn new_key() -> PrivateKey {
    PrivateKey::random(&mut russh::keys::key::safe_rng(), russh::keys::Algorithm::Ed25519).unwrap()
}

impl Default for SftpOptions {
    fn default() -> Self {
        Self { posix_rename: true, host_key: new_key(), user_key: None, door: Door::Open }
    }
}

struct Ssh {
    root: PathBuf,
    opts: SftpOptions,
    channels: HashMap<ChannelId, Channel<Msg>>,
}

impl russh::server::Handler for Ssh {
    type Error = russh::Error;
    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == USER && password == PASSWORD { Auth::Accept } else { Auth::reject() })
    }
    async fn auth_publickey(&mut self, user: &str, key: VerifiedPublicKey<'_>) -> Result<Auth, Self::Error> {
        let ok = user == USER && self.opts.user_key.as_ref().is_some_and(|k| k.key_data() == key.public_key.key_data());
        Ok(if ok { Auth::Accept } else { Auth::reject() })
    }
    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: russh::server::ChannelOpenHandle,
        _s: &mut Session,
    ) -> Result<(), Self::Error> {
        self.channels.insert(channel.id(), channel);
        reply.accept().await;
        Ok(())
    }
    async fn subsystem_request(&mut self, id: ChannelId, name: &str, session: &mut Session) -> Result<(), Self::Error> {
        match self.channels.remove(&id) {
            _ if self.opts.door == Door::Refused => session.channel_failure(id)?,
            _ if self.opts.door == Door::LineLost => return Err(russh::Error::Disconnect),
            _ if self.opts.door == Door::Shut => {
                session.channel_success(id)?;
                session.close(id)?;
            }
            Some(ch) if name == "sftp" => {
                session.channel_success(id)?;
                let h = Sftp { root: self.root.clone(), posix_rename: self.opts.posix_rename, next: 0, files: HashMap::new(), dirs: HashMap::new() };
                russh_sftp::server::run(ch.into_stream(), h).await;
            }
            _ => session.channel_failure(id)?,
        }
        Ok(())
    }
}

struct Sftp {
    root: PathBuf,
    posix_rename: bool,
    next: u32,
    files: HashMap<Vec<u8>, std::fs::File>,
    dirs: HashMap<Vec<u8>, Vec<NamedFile>>,
}

fn code(e: std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}
fn ok(id: u32) -> Status {
    Status { id, status_code: StatusCode::Ok, error_message: "Ok".into(), language_tag: "en".into() }
}
fn attrs(m: &std::fs::Metadata) -> FileAttributes {
    let mut a = FileAttributes::empty();
    a.size = Some(m.len());
    a.permissions = Some(if m.is_dir() { 0o040755 } else if m.permissions().readonly() { 0o100444 } else { 0o100644 });
    (a.uid, a.gid) = (Some(1000), Some(1000));
    let t = m.modified().unwrap().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as u32);
    (a.atime, a.mtime) = (Some(t), Some(t));
    a
}

impl Sftp {
    fn at(&self, p: &SftpString) -> PathBuf {
        let mut out = self.root.clone();
        for part in p.split('/').filter(|s| !s.is_empty() && *s != "." && *s != "..") {
            out.push(part);
        }
        out
    }
    fn handle(&mut self) -> Vec<u8> {
        self.next += 1;
        self.next.to_string().into_bytes()
    }
    fn apply(&self, p: &Path, a: &FileAttributes) -> Result<(), StatusCode> {
        if let Some(s) = a.size {
            std::fs::OpenOptions::new().write(true).open(p).and_then(|f| f.set_len(s)).map_err(code)?;
        }
        if let Some(t) = a.mtime {
            let t = std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::from(t));
            std::fs::OpenOptions::new().write(true).open(p).and_then(|f| f.set_modified(t)).map_err(code)?;
        }
        if let Some(m) = a.permissions {
            let mut p2 = std::fs::metadata(p).map_err(code)?.permissions();
            p2.set_readonly(m & 0o200 == 0);
            std::fs::set_permissions(p, p2).map_err(code)?;
        }
        Ok(())
    }
}

impl russh_sftp::server::Handler for Sftp {
    type Error = StatusCode;
    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }
    async fn init(&mut self, _v: u32, _e: HashMap<String, String>) -> Result<Version, StatusCode> {
        let mut v = Version::new();
        if self.posix_rename {
            v.extensions.insert("posix-rename@openssh.com".into(), "1".into());
        }
        Ok(v)
    }
    async fn realpath(&mut self, id: u32, p: SftpString) -> Result<Name, StatusCode> {
        let p = p.to_string();
        Ok(Name { id, files: vec![NamedFile::dummy(if p == "." { "/" } else { &p })] })
    }
    async fn stat(&mut self, id: u32, p: SftpString) -> Result<Attrs, StatusCode> {
        Ok(Attrs { id, attrs: attrs(&std::fs::metadata(self.at(&p)).map_err(code)?) })
    }
    async fn lstat(&mut self, id: u32, p: SftpString) -> Result<Attrs, StatusCode> {
        self.stat(id, p).await
    }
    async fn fstat(&mut self, id: u32, h: SftpHandle) -> Result<Attrs, StatusCode> {
        let f = self.files.get(h.as_bytes()).ok_or(StatusCode::Failure)?;
        Ok(Attrs { id, attrs: attrs(&f.metadata().map_err(code)?) })
    }
    async fn setstat(&mut self, id: u32, p: SftpString, a: FileAttributes) -> Result<Status, StatusCode> {
        self.apply(&self.at(&p), &a)?;
        Ok(ok(id))
    }
    async fn fsetstat(&mut self, id: u32, h: SftpHandle, a: FileAttributes) -> Result<Status, StatusCode> {
        let f = self.files.get(h.as_bytes()).ok_or(StatusCode::Failure)?;
        if let Some(s) = a.size {
            f.set_len(s).map_err(code)?;
        }
        Ok(ok(id))
    }
    async fn opendir(&mut self, id: u32, p: SftpString) -> Result<Handle, StatusCode> {
        let mut all = vec![];
        for e in std::fs::read_dir(self.at(&p)).map_err(code)?.flatten() {
            all.push(NamedFile::new(e.file_name().to_string_lossy().into_owned(), attrs(&e.metadata().map_err(code)?)));
        }
        let h = self.handle();
        self.dirs.insert(h.clone(), all);
        Ok(Handle { id, handle: h.into() })
    }
    async fn readdir(&mut self, id: u32, h: SftpHandle) -> Result<Name, StatusCode> {
        let all = self.dirs.get_mut(h.as_bytes()).ok_or(StatusCode::Failure)?;
        if all.is_empty() {
            return Err(StatusCode::Eof);
        }
        let n = all.len().min(100);
        Ok(Name { id, files: all.drain(..n).collect() })
    }
    async fn open(&mut self, id: u32, p: SftpString, f: OpenFlags, _a: FileAttributes) -> Result<Handle, StatusCode> {
        let file = std::fs::OpenOptions::new()
            .read(f.contains(OpenFlags::READ))
            .write(f.contains(OpenFlags::WRITE))
            .create(f.contains(OpenFlags::CREATE))
            .truncate(f.contains(OpenFlags::TRUNCATE))
            .open(self.at(&p))
            .map_err(code)?;
        let h = self.handle();
        self.files.insert(h.clone(), file);
        Ok(Handle { id, handle: h.into() })
    }
    async fn close(&mut self, id: u32, h: SftpHandle) -> Result<Status, StatusCode> {
        self.files.remove(h.as_bytes());
        self.dirs.remove(h.as_bytes());
        Ok(ok(id))
    }
    async fn read(&mut self, id: u32, h: SftpHandle, offset: u64, len: u32) -> Result<Data, StatusCode> {
        let f = self.files.get_mut(h.as_bytes()).ok_or(StatusCode::Failure)?;
        f.seek(SeekFrom::Start(offset)).map_err(code)?;
        // Short answers are legal, so give some to keep the client honest.
        let len = if offset.is_multiple_of(5) { len.min(20_000) } else { len };
        let mut data = vec![0; len as usize];
        let n = f.read(&mut data).map_err(code)?;
        if n == 0 {
            return Err(StatusCode::Eof);
        }
        data.truncate(n);
        Ok(Data { id, data })
    }
    async fn write(&mut self, id: u32, h: SftpHandle, offset: u64, data: Vec<u8>) -> Result<Status, StatusCode> {
        let f = self.files.get_mut(h.as_bytes()).ok_or(StatusCode::Failure)?;
        f.seek(SeekFrom::Start(offset)).map_err(code)?;
        f.write_all(&data).map_err(code)?;
        Ok(ok(id))
    }
    async fn remove(&mut self, id: u32, p: SftpString) -> Result<Status, StatusCode> {
        std::fs::remove_file(self.at(&p)).map_err(code)?;
        Ok(ok(id))
    }
    async fn mkdir(&mut self, id: u32, p: SftpString, _a: FileAttributes) -> Result<Status, StatusCode> {
        std::fs::create_dir(self.at(&p)).map_err(code)?;
        Ok(ok(id))
    }
    async fn rmdir(&mut self, id: u32, p: SftpString) -> Result<Status, StatusCode> {
        std::fs::remove_dir(self.at(&p)).map_err(code)?;
        Ok(ok(id))
    }
    async fn rename(&mut self, id: u32, a: SftpString, b: SftpString) -> Result<Status, StatusCode> {
        if self.at(&b).exists() {
            return Err(StatusCode::Failure);
        }
        std::fs::rename(self.at(&a), self.at(&b)).map_err(code)?;
        Ok(ok(id))
    }
    async fn extended(&mut self, id: u32, request: String, data: Vec<u8>) -> Result<Packet, StatusCode> {
        if request != "posix-rename@openssh.com" || !self.posix_rename {
            return Err(StatusCode::OpUnsupported);
        }
        let mut rest = &data[..];
        let mut take = || {
            let n = u32::from_be_bytes(rest[..4].try_into().unwrap()) as usize;
            let s = SftpString::from(String::from_utf8(rest[4..4 + n].to_vec()).unwrap());
            rest = &rest[4 + n..];
            s
        };
        let (a, b) = (take(), take());
        std::fs::rename(self.at(&a), self.at(&b)).map_err(code)?;
        Ok(Packet::Status(ok(id)))
    }
}

pub async fn sftp(root: &Path, port: u16, opts: SftpOptions) -> Server {
    let l = listener(port).await;
    let port = l.local_addr().unwrap().port();
    let mut config = russh::server::Config::default();
    config.keys = vec![opts.host_key.clone()];
    config.auth_rejection_time = std::time::Duration::from_millis(50);
    config.auth_rejection_time_initial = Some(std::time::Duration::ZERO);
    let config = Arc::new(config);
    let root = root.to_path_buf();
    let task = tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let _ = s.set_nodelay(true);
            let h = Ssh { root: root.clone(), opts: opts.clone(), channels: HashMap::new() };
            let config = config.clone();
            tokio::spawn(async move {
                if let Ok(running) = russh::server::run_stream(config, s, h).await {
                    let _ = running.await;
                }
            });
        }
    });
    Server { port, task }
}

// ---------------------------------------------------------------- FTP and FTPS

#[derive(Debug)]
struct FtpAuth;

#[async_trait::async_trait]
impl unftp_core::auth::Authenticator for FtpAuth {
    async fn authenticate(
        &self,
        user: &str,
        c: &unftp_core::auth::Credentials,
    ) -> Result<unftp_core::auth::Principal, unftp_core::auth::AuthenticationError> {
        if user == USER && c.password.as_deref() == Some(PASSWORD) {
            Ok(unftp_core::auth::Principal { username: user.into() })
        } else {
            Err(unftp_core::auth::AuthenticationError::BadPassword)
        }
    }
}

pub async fn ftp(root: &Path, port: u16, cert: Option<(PathBuf, PathBuf)>, passive: std::ops::RangeInclusive<u16>) -> Server {
    let l = listener(port).await;
    let port = l.local_addr().unwrap().port();
    let root = root.to_path_buf();
    let mut b = libunftp::ServerBuilder::with_authenticator(
        Box::new(move || unftp_sbe_fs::Filesystem::new(root.clone()).unwrap()),
        Arc::new(FtpAuth),
    )
    .passive_ports(passive);
    if let Some((c, k)) = cert {
        b = b.ftps(c, k);
    }
    let server = b.build().unwrap();
    let task = tokio::spawn(async move {
        let _ = server.listen_with_listener(l).await;
    });
    Server { port, task }
}

/// A throwaway self-signed certificate for 127.0.0.1 and localhost.
pub fn self_signed(dir: &Path) -> (PathBuf, PathBuf) {
    let c = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into(), "localhost".into()]).unwrap();
    let (cert, key) = (dir.join("cert.pem"), dir.join("key.pem"));
    std::fs::write(&cert, c.cert.pem()).unwrap();
    std::fs::write(&key, c.signing_key.serialize_pem()).unwrap();
    (cert, key)
}

// ---------------------------------------------------------------- S3 and WebDAV

pub async fn s3(root: &Path, port: u16) -> Server {
    use hyper_util::rt::{TokioExecutor, TokioIo};
    let mut b = s3s::service::S3ServiceBuilder::new(s3s_fs::FileSystem::new(root).unwrap());
    b.set_auth(s3s::auth::SimpleAuth::from_single(ACCESS_KEY, SECRET_KEY));
    let service = b.build();
    let l = listener(port).await;
    let port = l.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let http = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new());
        while let Ok((s, _)) = l.accept().await {
            let conn = http.serve_connection(TokioIo::new(s), service.clone()).into_owned();
            tokio::spawn(async move {
                let _ = conn.await;
            });
        }
    });
    Server { port, task }
}

pub async fn webdav(root: &Path, port: u16) -> Server {
    use base64::Engine;
    use hyper::service::service_fn;
    let dav = dav_server::DavHandler::builder()
        .filesystem(dav_server::localfs::LocalFs::new(root, false, false, false))
        .locksystem(dav_server::fakels::FakeLs::new())
        .build_handler();
    let want = format!("Basic {}", base64::engine::general_purpose::STANDARD.encode(format!("{USER}:{PASSWORD}")));
    let l = listener(port).await;
    let port = l.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        while let Ok((s, _)) = l.accept().await {
            let (dav, want) = (dav.clone(), want.clone());
            tokio::spawn(async move {
                let service = service_fn(move |req: hyper::Request<hyper::body::Incoming>| {
                    let (dav, want) = (dav.clone(), want.clone());
                    async move {
                        if req.headers().get("authorization").and_then(|v| v.to_str().ok()) != Some(want.as_str()) {
                            let r = hyper::Response::builder().status(401).body(dav_server::body::Body::from("no")).unwrap();
                            return Ok::<_, std::convert::Infallible>(r);
                        }
                        Ok(dav.handle(req).await)
                    }
                });
                let _ = hyper::server::conn::http1::Builder::new().serve_connection(hyper_util::rt::TokioIo::new(s), service).await;
            });
        }
    });
    Server { port, task }
}

// ---------------------------------------------------------------- A bad network

/// Forwards to a server and cuts every connection when told to, or once a
/// number of bytes has gone towards the server.
pub struct Breaker {
    pub port: u16,
    cut: broadcast::Sender<()>,
    budget: Arc<AtomicU64>,
    cuts: Arc<AtomicU64>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Breaker {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Breaker {
    pub async fn new(target: u16) -> Self {
        let l = listener(0).await;
        let port = l.local_addr().unwrap().port();
        let (cut, _) = broadcast::channel(4);
        let budget = Arc::new(AtomicU64::new(u64::MAX));
        let cuts = Arc::new(AtomicU64::new(0));
        let (tx, left, made) = (cut.clone(), budget.clone(), cuts.clone());
        let task = tokio::spawn(async move {
            while let Ok((mut a, _)) = l.accept().await {
                let Ok(mut b) = TcpStream::connect(("127.0.0.1", target)).await else { continue };
                let (mut stop, tx, left, made) = (tx.subscribe(), tx.clone(), left.clone(), made.clone());
                tokio::spawn(async move {
                    let (mut ar, mut aw) = a.split();
                    let (mut br, mut bw) = b.split();
                    let count = |n: u64| {
                        let was = left.load(Ordering::SeqCst);
                        if was == u64::MAX {
                            return true;
                        }
                        if was <= n {
                            // One failure, then the network is fine again.
                            left.store(u64::MAX, Ordering::SeqCst);
                            made.fetch_add(1, Ordering::SeqCst);
                            let _ = tx.send(());
                            return false;
                        }
                        left.fetch_sub(n, Ordering::SeqCst);
                        true
                    };
                    let up = async {
                        let mut buf = vec![0; 64 * 1024];
                        while let Ok(n) = ar.read(&mut buf).await {
                            if n == 0 || !count(n as u64) || bw.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    };
                    let down = async {
                        let mut buf = vec![0; 64 * 1024];
                        while let Ok(n) = br.read(&mut buf).await {
                            if n == 0 || !count(n as u64) || aw.write_all(&buf[..n]).await.is_err() {
                                break;
                            }
                        }
                    };
                    tokio::select! { () = up => {}, () = down => {}, _ = stop.recv() => {} }
                });
            }
        });
        Self { port, cut, budget, cuts, task }
    }
    /// How often a running transfer really lost its connection.
    pub fn cuts(&self) -> u64 {
        self.cuts.load(Ordering::SeqCst)
    }
    pub fn cut_after(&self, bytes: u64) {
        self.budget.store(bytes, Ordering::SeqCst);
    }
    pub fn cut_now(&self) {
        let _ = self.cut.send(());
    }
}

/// Repeatable bytes that never line up with block sizes.
pub fn noise(len: usize, seed: u64) -> Vec<u8> {
    let mut x = seed | 1;
    let mut out = Vec::with_capacity(len + 8);
    while out.len() < len {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.truncate(len);
    out
}
