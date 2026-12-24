// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use super::*;
use futures::StreamExt;
use russh::{ChannelMsg, client};
use russh::keys::{HashAlg, PrivateKeyWithHashAlg, PublicKey};
use russh_sftp::client::RawSftpSession;
use russh_sftp::client::error::Error as SftpError;
use russh_sftp::client::rawsession::{Limits, PendingWrite};
use russh_sftp::protocol::{FileAttributes, OpenFlags, SftpHandle, StatusCode};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

/// Tests bring their own agent, so they never ask the one with the user's keys.
#[cfg(windows)]
fn agent_pipe() -> String {
    #[cfg(debug_assertions)]
    if let Ok(p) = std::env::var("FERRYBOX_TEST_AGENT") {
        return p;
    }
    r"\\.\pipe\openssh-ssh-agent".into()
}

#[derive(Clone)]
pub enum SshAuth {
    Password(String),
    Key { path: String, passphrase: Option<String> },
    Agent,
}

#[derive(Clone)]
pub struct SftpConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: SshAuth,
    pub max_parallel: usize,
}

/// Host keys the user has accepted, in OpenSSH one-line format.
pub trait HostKeys: Send + Sync {
    fn known(&self, host: &str, port: u16) -> Vec<String>;
    /// Remember what the server offered, so accepting it later cannot be tricked
    /// into trusting a different key.
    fn offered(&self, host: &str, port: u16, key: &str, fingerprint: &str);
}

enum Verdict {
    Unknown { algorithm: String, fingerprint: String },
    Changed { algorithm: String, fingerprint: String, previous: Vec<String> },
}

struct Client {
    host: String,
    port: u16,
    keys: Arc<dyn HostKeys>,
    verdict: Arc<Mutex<Option<Verdict>>>,
}

pub fn fingerprint(key: &PublicKey) -> String {
    key.fingerprint(HashAlg::Sha256).to_string()
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &russh::keys::PublicKeyOrCertificate) -> Result<bool, Self::Error> {
        let key = match key {
            russh::keys::PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            russh::keys::PublicKeyOrCertificate::Certificate(c) => PublicKey::from(c.public_key().clone()),
        };
        let known: Vec<PublicKey> = self
            .keys
            .known(&self.host, self.port)
            .iter()
            .filter_map(|k| PublicKey::from_openssh(k).ok())
            .collect();
        if known.iter().any(|k| k.key_data() == key.key_data()) {
            return Ok(true);
        }
        let fp = fingerprint(&key);
        let line = PublicKey::from(key.key_data().clone()).to_openssh().unwrap_or_default();
        self.keys.offered(&self.host, self.port, &line, &fp);
        let algorithm = key.algorithm().to_string();
        let verdict = if known.is_empty() {
            Verdict::Unknown { algorithm, fingerprint: fp }
        } else {
            Verdict::Changed { algorithm, fingerprint: fp, previous: known.iter().map(fingerprint).collect() }
        };
        *self.verdict.lock().unwrap_or_else(PoisonError::into_inner) = Some(verdict);
        Ok(false)
    }
}

fn verdict_error(v: Verdict, host: &str, port: u16) -> AppError {
    match v {
        Verdict::Unknown { algorithm, fingerprint } => {
            AppError::new(ErrorKind::HostKeyUnknown, format!("This is the first time Ferrybox connects to {host}."))
                .hint("Compare the fingerprint with the one your host published, then trust it.")
                .data(serde_json::json!({ "host": host, "port": port, "algorithm": algorithm, "fingerprint": fingerprint }))
        }
        Verdict::Changed { algorithm, fingerprint, previous } => {
            AppError::new(ErrorKind::HostKeyChanged, format!("The identity of {host} has changed since you last connected."))
                .hint("Someone could be intercepting the connection. Ask the server's owner before you continue.")
                .data(serde_json::json!({
                    "host": host, "port": port, "algorithm": algorithm,
                    "fingerprint": fingerprint, "previous": previous,
                }))
        }
    }
}

impl From<russh::Error> for AppError {
    fn from(e: russh::Error) -> Self {
        match e {
            russh::Error::IO(io) => io.into(),
            russh::Error::ConnectionTimeout | russh::Error::KeepaliveTimeout | russh::Error::InactivityTimeout => {
                AppError::new(ErrorKind::Timeout, "The server stopped answering.").hint("Try again in a moment.")
            }
            russh::Error::NoCommonAlgo { .. } => {
                AppError::new(ErrorKind::Unsupported, "This server only offers outdated encryption that Ferrybox refuses.")
                    .hint("Ask the server's owner to update its SSH software.")
            }
            other => AppError::network(format!("The SSH connection failed: {other}.")),
        }
    }
}

fn sftp_err(e: SftpError, p: &str) -> AppError {
    match e {
        SftpError::Status(s) => match s.status_code {
            StatusCode::NoSuchFile => AppError::not_found(p),
            StatusCode::PermissionDenied => {
                AppError::new(ErrorKind::PermissionDenied, format!("The server refused access to “{p}”."))
                    .hint("Check the permissions, or sign in as a user who may change it.")
            }
            StatusCode::OpUnsupported => AppError::unsupported("that operation"),
            StatusCode::NoConnection | StatusCode::ConnectionLost => AppError::network("The connection was lost."),
            _ => {
                let m = s.error_message.to_lowercase();
                if m.contains("no space") || m.contains("quota") {
                    AppError::new(ErrorKind::NoSpace, "The server has no space left.")
                        .hint("Free some space there, then retry the transfer.")
                } else {
                    AppError::new(ErrorKind::Internal, format!("The server reported a problem with “{p}”: {}.", s.error_message.trim_end_matches('.')))
                        .hint("Check that the name is allowed and the folder is not full.")
                }
            }
        },
        SftpError::Timeout => AppError::new(ErrorKind::Timeout, "The server took too long to answer.").hint("Try again in a moment."),
        other => {
            tracing::info!(error = %other, "sftp session ended");
            AppError::network("The connection was lost.")
        }
    }
}

/// One SFTP channel. Each transfer borrows its own so a slow one cannot starve
/// the others or the folder listing.
struct Chan {
    raw: RawSftpSession,
    posix_rename: bool,
    fsync: bool,
    read_len: u32,
    write_len: usize,
}

pub struct SftpRemote {
    cfg: SftpConfig,
    session: Arc<client::Handle<Client>>,
    main: Arc<Chan>,
    idle: Arc<Mutex<Vec<Arc<Chan>>>>,
}

fn no_sftp(detail: &str) -> AppError {
    AppError::new(ErrorKind::Unsupported, "This account cannot use SFTP on that server.")
        .hint(format!("Ask the server's owner to enable the SFTP subsystem. ({detail})"))
}

/// The channel ended early. If the connection still works, the server does not
/// want this account to use SFTP; otherwise the line was lost.
async fn why_closed(session: &client::Handle<Client>, detail: &str) -> AppError {
    let alive = tokio::time::timeout(std::time::Duration::from_secs(10), session.channel_open_session()).await;
    if matches!(alive, Ok(Ok(_))) { no_sftp(detail) } else { AppError::network("The connection was lost.") }
}

async fn open_chan(session: &client::Handle<Client>) -> Result<Chan> {
    let mut channel = session.channel_open_session().await?;
    channel.request_subsystem(true, "sftp").await?;
    loop {
        match channel.wait().await {
            Some(ChannelMsg::Success) => break,
            Some(ChannelMsg::Failure) => return Err(no_sftp("refused")),
            Some(ChannelMsg::Eof | ChannelMsg::Close) | None => return Err(why_closed(session, "closed").await),
            Some(_) => {}
        }
    }
    let mut raw = RawSftpSession::new(channel.into_stream());
    raw.set_timeout(45);
    let version = match raw.init().await {
        Ok(v) => v,
        Err(e @ SftpError::Timeout) => return Err(sftp_err(e, "/")),
        Err(e) => return Err(why_closed(session, &e.to_string()).await),
    };
    let has = |n: &str| version.extensions.contains_key(n);
    let (mut read_len, mut write_len) = (32 * 1024u32, 32 * 1024usize);
    if has("limits@openssh.com")
        && let Ok(l) = raw.limits().await
    {
        // Larger packets help on fast links; stay well inside what is allowed.
        if l.max_read_len > 0 {
            read_len = l.max_read_len.min(128 * 1024) as u32;
        }
        if l.max_write_len > 0 {
            write_len = l.max_write_len.min(128 * 1024) as usize;
        }
        raw.set_limits(Limits::from(l));
    }
    Ok(Chan { posix_rename: has("posix-rename@openssh.com"), fsync: has("fsync@openssh.com"), raw, read_len, write_len })
}

async fn authenticate(session: &mut client::Handle<Client>, cfg: &SftpConfig) -> Result<()> {
    let failed = |hint: &str| {
        AppError::new(ErrorKind::AuthFailed, format!("{} did not accept the sign-in for “{}”.", cfg.host, cfg.user)).hint(hint)
    };
    match &cfg.auth {
        SshAuth::Password(password) => {
            if session.authenticate_password(&cfg.user, password).await?.success() {
                return Ok(());
            }
            // Many servers only allow the password through keyboard-interactive.
            use client::KeyboardInteractiveAuthResponse as R;
            let mut reply = session.authenticate_keyboard_interactive_start(&cfg.user, None::<String>).await?;
            for _ in 0..4 {
                match reply {
                    R::Success => return Ok(()),
                    R::Failure { .. } => break,
                    R::InfoRequest { prompts, .. } => {
                        if prompts.iter().any(|p| !p.prompt.to_lowercase().contains("password")) {
                            return Err(AppError::new(ErrorKind::Unsupported, format!("{} asks for a one-time code.", cfg.host))
                                .hint("Ferrybox cannot answer that. Use a key file or ssh-agent for this site."));
                        }
                        let answers = prompts.iter().map(|_| password.clone()).collect();
                        reply = session.authenticate_keyboard_interactive_respond(answers).await?;
                    }
                }
            }
            Err(failed("Check the user name and password."))
        }
        SshAuth::Key { path: key_path, passphrase } => {
            let key = russh::keys::load_secret_key(local::native(key_path), passphrase.as_deref()).map_err(|e| match e {
                russh::keys::Error::KeyIsEncrypted => {
                    AppError::new(ErrorKind::NeedPassword, "This key file is protected by a passphrase.")
                        .data(serde_json::json!({ "what": "passphrase" }))
                }
                russh::keys::Error::IO(io) => AppError::new(ErrorKind::Invalid, format!("The key file could not be opened: {io}."))
                    .hint("Check the path in the site's settings."),
                e if passphrase.is_some() => AppError::new(ErrorKind::NeedPassword, "That passphrase does not open the key file.")
                    .hint(e.to_string())
                    .data(serde_json::json!({ "what": "passphrase" })),
                e => AppError::new(ErrorKind::Invalid, "That file is not a private key Ferrybox can read.")
                    .hint(format!("OpenSSH, PEM and PuTTY keys work. ({e})")),
            })?;
            let hash = if key.algorithm().is_rsa() { session.best_supported_rsa_hash().await?.flatten() } else { None };
            let key = PrivateKeyWithHashAlg::new(Arc::new(key), hash);
            if session.authenticate_publickey(&cfg.user, key).await?.success() {
                return Ok(());
            }
            Err(failed("The server does not know this key. Add its public half to authorized_keys."))
        }
        SshAuth::Agent => {
            #[cfg(windows)]
            let agent = {
                use russh::keys::agent::client::AgentClient;
                match AgentClient::connect_named_pipe(agent_pipe()).await {
                    Ok(a) => Ok(a.dynamic()),
                    Err(_) => AgentClient::connect_pageant().await.map(AgentClient::dynamic),
                }
            };
            #[cfg(not(windows))]
            let agent = russh::keys::agent::client::AgentClient::connect_env().await.map(|a| a.dynamic());
            let mut agent = agent.map_err(|_| {
                AppError::new(ErrorKind::AuthFailed, "No SSH agent is running.")
                    .hint(if cfg!(windows) {
                        "Start the “OpenSSH Authentication Agent” service or Pageant, then try again."
                    } else {
                        "Start ssh-agent before Ferrybox, so that SSH_AUTH_SOCK is set."
                    })
            })?;
            let ids = agent
                .request_identities()
                .await
                .map_err(|e| AppError::new(ErrorKind::AuthFailed, format!("The SSH agent did not answer: {e}.")))?;
            if ids.is_empty() {
                return Err(AppError::new(ErrorKind::AuthFailed, "The SSH agent holds no keys.").hint("Add one with ssh-add, then try again."));
            }
            let rsa = session.best_supported_rsa_hash().await?.flatten();
            for id in ids {
                let russh::keys::agent::AgentIdentity::PublicKey { key, .. } = id else { continue };
                let hash = if key.algorithm().is_rsa() { rsa } else { None };
                if let Ok(r) = session.authenticate_publickey_with(&cfg.user, key, hash, &mut agent).await
                    && r.success()
                {
                    return Ok(());
                }
            }
            Err(failed("None of the keys in your SSH agent were accepted."))
        }
    }
}

impl SftpRemote {
    pub async fn connect(cfg: SftpConfig, keys: Arc<dyn HostKeys>) -> Result<Self> {
        let known: Vec<_> = keys
            .known(&cfg.host, cfg.port)
            .iter()
            .filter_map(|k| PublicKey::from_openssh(k).ok())
            .map(|k| k.algorithm())
            .collect();
        let mut config = client::Config::default();
        config.keepalive_interval = Some(Duration::from_secs(20));
        config.keepalive_max = 3;
        config.window_size = 8 * 1024 * 1024;
        // Ask for the kind of key we already know, or a server with several keys
        // would look like it had changed.
        let mut order = config.preferred.key.to_vec();
        order.sort_by_key(|a| !known.iter().any(|k| k == a || (k.clone().is_rsa() && a.clone().is_rsa())));
        config.preferred.key = order.into();

        let verdict = Arc::new(Mutex::new(None));
        let handler = Client { host: cfg.host.clone(), port: cfg.port, keys, verdict: verdict.clone() };
        let connect = async {
            let line = tokio::net::TcpStream::connect((cfg.host.as_str(), cfg.port)).await?;
            line.set_nodelay(true)?;
            client::connect_stream(Arc::new(config), super::pump::Pump::new(line), handler).await
        };
        let session = tokio::time::timeout(Duration::from_secs(20), connect).await;
        if let Some(v) = verdict.lock().unwrap_or_else(PoisonError::into_inner).take() {
            return Err(verdict_error(v, &cfg.host, cfg.port));
        }
        let mut session = session.map_err(|_| {
            AppError::new(ErrorKind::Timeout, format!("{} did not answer.", cfg.host)).hint("Check the address and port, and any firewall.")
        })??;
        authenticate(&mut session, &cfg).await?;
        let main = Arc::new(open_chan(&session).await?);
        Ok(Self { cfg, session: Arc::new(session), main, idle: Arc::default() })
    }

    async fn borrow(&self) -> Result<Lease> {
        let idle = self.idle.lock().unwrap_or_else(PoisonError::into_inner).pop();
        let chan = match idle {
            Some(c) => c,
            None => Arc::new(open_chan(&self.session).await?),
        };
        Ok(Lease { chan, handle: None, pool: self.idle.clone(), broken: false })
    }
}

/// Returns its channel and closes its file when dropped, however that happens.
struct Lease {
    chan: Arc<Chan>,
    handle: Option<SftpHandle>,
    pool: Arc<Mutex<Vec<Arc<Chan>>>>,
    broken: bool,
}

impl Drop for Lease {
    fn drop(&mut self) {
        if self.broken {
            return;
        }
        let (chan, pool, handle) = (self.chan.clone(), self.pool.clone(), self.handle.take());
        let give_back = move |chan| pool.lock().unwrap_or_else(PoisonError::into_inner).push(chan);
        match (handle, tokio::runtime::Handle::try_current()) {
            (Some(h), Ok(rt)) => {
                rt.spawn(async move {
                    if chan.raw.close(h).await.is_ok() {
                        give_back(chan);
                    }
                });
            }
            (None, _) => give_back(chan),
            _ => {}
        }
    }
}

fn convert(p: &str, a: &FileAttributes, longname: Option<&str>) -> Entry {
    let kind = match a.permissions.map(|m| m & 0o170000) {
        Some(0o040000) => EntryKind::Dir,
        Some(0o120000) => EntryKind::Symlink,
        Some(0o100000) | Some(0) | None => EntryKind::File,
        _ => EntryKind::Other,
    };
    let mut e = Entry::new(p, kind);
    e.size = if kind == EntryKind::File { a.size } else { None };
    e.mtime = a.mtime.map(|t| i64::from(t) * 1000);
    e.mode = a.permissions.map(|m| m & 0o7777);
    // The long listing carries names where the attributes only have numbers.
    let col = |i: usize| longname.and_then(|l| l.split_whitespace().nth(i)).map(str::to_string);
    e.owner = a.user.clone().or_else(|| col(2)).or_else(|| a.uid.map(|u| u.to_string()));
    e.group = a.group.clone().or_else(|| col(3)).or_else(|| a.gid.map(|g| g.to_string()));
    e
}

fn attrs_only(f: impl FnOnce(&mut FileAttributes)) -> FileAttributes {
    let mut a = FileAttributes::empty();
    f(&mut a);
    a
}

#[async_trait]
impl Remote for SftpRemote {
    fn caps(&self) -> Caps {
        Caps {
            resume_upload: true,
            temp_rename: true,
            atomic_replace: self.main.posix_rename,
            chmod: true,
            set_mtime: true,
            presign: false,
            object_metadata: false,
            mtime_slack_ms: 1000,
            max_parallel: self.cfg.max_parallel,
        }
    }

    fn is_alive(&self) -> bool {
        !self.session.is_closed()
    }

    async fn home(&self) -> Result<String> {
        let n = self.main.raw.realpath(".").await.map_err(|e| sftp_err(e, "."))?;
        let p = n.files.first().map(|f| f.filename.to_string()).unwrap_or_else(|| "/".into());
        path::normalize(&p, false)
    }

    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let raw = &self.main.raw;
        let h = raw.opendir(dir).await.map_err(|e| sftp_err(e, dir))?.handle;
        let mut out = vec![];
        let res = loop {
            match raw.readdir(h.clone()).await {
                Ok(batch) => {
                    for f in batch.files {
                        let name = f.filename.to_string();
                        if name == "." || name == ".." || name.contains('/') {
                            continue;
                        }
                        out.push(convert(&path::join(dir, &name), &f.attrs, Some(&f.longname)));
                    }
                }
                Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break Ok(()),
                Err(e) => break Err(sftp_err(e, dir)),
            }
        };
        let _ = raw.close(h).await;
        res?;
        // Find out what links point at, a few at a time.
        let links: Vec<usize> = (0..out.len()).filter(|&i| out[i].kind == EntryKind::Symlink).collect();
        let found: Vec<_> = futures::stream::iter(links.into_iter().map(|i| {
            let p = out[i].path.clone();
            async move { (i, raw.stat(p).await.ok()) }
        }))
        .buffer_unordered(16)
        .collect()
        .await;
        for (i, target) in found {
            if let Some(t) = target {
                out[i].link_dir = t.attrs.is_dir();
                out[i].size = if t.attrs.is_dir() { None } else { t.attrs.size };
            }
        }
        Ok(out)
    }

    async fn stat(&self, p: &str) -> Result<Option<Entry>> {
        let a = match self.main.raw.lstat(p).await {
            Ok(a) => a.attrs,
            Err(SftpError::Status(s)) if s.status_code == StatusCode::NoSuchFile => return Ok(None),
            Err(e) => return Err(sftp_err(e, p)),
        };
        let mut e = convert(p, &a, None);
        if e.kind == EntryKind::Symlink
            && let Ok(t) = self.main.raw.stat(p).await
        {
            e.link_dir = t.attrs.is_dir();
            e.size = if e.link_dir { None } else { t.attrs.size };
            e.mtime = t.attrs.mtime.map(|t| i64::from(t) * 1000);
        }
        Ok(Some(e))
    }

    async fn mkdir(&self, p: &str) -> Result<()> {
        self.main.raw.mkdir(p, FileAttributes::empty()).await.map_err(|e| sftp_err(e, p))?;
        Ok(())
    }
    async fn remove_file(&self, p: &str) -> Result<()> {
        self.main.raw.remove(p).await.map_err(|e| sftp_err(e, p))?;
        Ok(())
    }
    async fn remove_dir(&self, p: &str) -> Result<()> {
        self.main.raw.rmdir(p).await.map_err(|e| sftp_err(e, p))?;
        Ok(())
    }

    async fn rename(&self, from: &str, to: &str, replace: bool) -> Result<()> {
        if replace && self.main.posix_rename {
            self.main.raw.posix_rename(from, to).await.map_err(|e| sftp_err(e, to))?;
            return Ok(());
        }
        // Plain rename must not overwrite, but not every server honours that.
        if self.stat(to).await?.is_some() {
            return Err(AppError::new(ErrorKind::AlreadyExists, format!("“{}” already exists.", path::name(to))));
        }
        self.main.raw.rename(from, to).await.map_err(|e| sftp_err(e, from))?;
        Ok(())
    }

    async fn read(&self, p: &str, offset: u64, len: Option<u64>) -> Result<ByteStream> {
        let mut lease = self.borrow().await?;
        let h = lease.chan.raw.open(p, OpenFlags::READ, FileAttributes::empty()).await.map_err(|e| sftp_err(e, p))?.handle;
        lease.handle = Some(h.clone());
        let size = lease.chan.raw.fstat(h.clone()).await.ok().and_then(|a| a.attrs.size);
        let end = match (size, len) {
            (Some(s), Some(l)) => s.min(offset.saturating_add(l)),
            (Some(s), None) => s,
            (None, Some(l)) => offset.saturating_add(l),
            (None, None) => u64::MAX,
        };
        let step = u64::from(lease.chan.read_len);
        let lease = Arc::new(lease);
        let p: Arc<str> = p.into();
        let starts = std::iter::successors(Some(offset), move |o| o.checked_add(step)).take_while(move |o| *o < end);
        let blocks = futures::stream::iter(starts)
            .map(move |at| {
                let (lease, h, p) = (lease.clone(), h.clone(), p.clone());
                async move {
                    let want = step.min(end - at) as u32;
                    let mut buf: Vec<u8> = Vec::new();
                    // Servers may answer with less than was asked for.
                    while (buf.len() as u32) < want {
                        let got = buf.len() as u32;
                        match lease.chan.raw.read(h.clone(), at + u64::from(got), want - got).await {
                            Ok(d) if d.data.is_empty() => break,
                            Ok(d) if buf.is_empty() => buf = d.data,
                            Ok(d) => buf.extend_from_slice(&d.data),
                            Err(SftpError::Status(s)) if s.status_code == StatusCode::Eof => break,
                            Err(e) => return Err(sftp_err(e, &p)),
                        }
                    }
                    let short = (buf.len() as u32) < want;
                    Ok((Bytes::from(buf), short))
                }
            })
            .buffered(32);
        // After a short block nothing later may be used, or bytes would shift.
        let stream = blocks.scan(false, |stop, item| {
            let out = if *stop {
                None
            } else {
                Some(match item {
                    Ok((b, short)) => {
                        *stop = short;
                        Ok(b)
                    }
                    Err(e) => {
                        *stop = true;
                        Err(e)
                    }
                })
            };
            futures::future::ready(out)
        });
        Ok(stream.filter(|r| futures::future::ready(!matches!(r, Ok(b) if b.is_empty()))).boxed())
    }

    async fn open_write(&self, p: &str, resume: Option<Checkpoint>, _meta: WriteMeta) -> Result<OpenedWriter> {
        let mut lease = self.borrow().await?;
        let want = resume.map_or(0, |c| c.offset);
        let mut flags = OpenFlags::WRITE | OpenFlags::CREATE;
        if want == 0 {
            flags |= OpenFlags::TRUNCATE;
        }
        let h = lease.chan.raw.open(p, flags, FileAttributes::empty()).await.map_err(|e| sftp_err(e, p))?.handle;
        lease.handle = Some(h.clone());
        let mut start = 0;
        if want > 0 {
            let size = lease.chan.raw.fstat(h.clone()).await.map_err(|e| sftp_err(e, p))?.attrs.size.unwrap_or(0);
            start = want.min(size);
            // Writes are sent side by side, so anything past the checkpoint may have holes.
            if size > start {
                lease.chan.raw.fsetstat(h, attrs_only(|a| a.size = Some(start))).await.map_err(|e| sftp_err(e, p))?;
            }
        }
        let writer = SftpWriter { lease, path: p.to_string(), sent: start, acked: start, pending: VecDeque::new(), failed: None };
        Ok(OpenedWriter { writer: Box::new(writer), start })
    }

    async fn set_mode(&self, p: &str, mode: u32) -> Result<()> {
        self.main
            .raw
            .setstat(p, attrs_only(|a| a.permissions = Some(mode & 0o7777)))
            .await
            .map_err(|e| sftp_err(e, p))?;
        Ok(())
    }

    async fn set_mtime(&self, p: &str, mtime_ms: i64) -> Result<()> {
        let Ok(t) = u32::try_from(mtime_ms.div_euclid(1000)) else { return Ok(()) };
        self.main
            .raw
            .setstat(
                p,
                attrs_only(|a| {
                    a.atime = Some(t);
                    a.mtime = Some(t);
                }),
            )
            .await
            .map_err(|e| sftp_err(e, p))?;
        Ok(())
    }
}

struct SftpWriter {
    lease: Lease,
    path: String,
    sent: u64,
    /// Everything before this has been confirmed by the server.
    acked: u64,
    pending: VecDeque<(u64, PendingWrite)>,
    /// The first write that went wrong. Nothing after it may count.
    failed: Option<AppError>,
}

const IN_FLIGHT: usize = 64;

impl SftpWriter {
    fn note(&mut self, end: u64, ack: std::result::Result<(), SftpError>) -> Result<()> {
        match ack {
            Ok(()) => {
                self.acked = end;
                Ok(())
            }
            Err(e) => {
                let e = sftp_err(e, &self.path);
                self.failed = Some(e.clone());
                Err(e)
            }
        }
    }
    fn sound(&self) -> Result<()> {
        self.failed.clone().map_or(Ok(()), Err)
    }
    async fn settle(&mut self, keep: usize) -> Result<()> {
        self.sound()?;
        while self.pending.len() > keep {
            if let Some((end, ack)) = self.pending.pop_front() {
                let ack = ack.await.map(drop);
                self.note(end, ack)?;
            }
        }
        Ok(())
    }
    /// Count what the server has confirmed by now, without waiting. After a
    /// lost line this decides how much has to be sent again.
    fn collect(&mut self) -> Result<()> {
        self.sound()?;
        while let Some((end, ack)) = self.pending.front_mut() {
            let end = *end;
            let Some(ack) = futures::FutureExt::now_or_never(ack) else { break };
            self.pending.pop_front();
            self.note(end, ack.map(drop))?;
        }
        Ok(())
    }
    async fn close(mut self: Box<Self>) -> Result<()> {
        if let Some(h) = self.lease.handle.take() {
            if self.lease.chan.fsync {
                let _ = self.lease.chan.raw.fsync(h.clone()).await;
            }
            // Some servers only report a full disk here.
            if let Err(e) = self.lease.chan.raw.close(h).await {
                self.lease.broken = true;
                return Err(sftp_err(e, &self.path));
            }
        }
        Ok(())
    }
}

#[async_trait]
impl RemoteWriter for SftpWriter {
    async fn write(&mut self, chunk: Bytes) -> Result<()> {
        let Some(h) = self.lease.handle.clone() else { return Err(AppError::internal("The remote file is already closed.")) };
        self.collect()?;
        for piece in chunk.chunks(self.lease.chan.write_len) {
            self.settle(IN_FLIGHT - 1).await?;
            let ack = self.lease.chan.raw.write_nowait(&h, self.sent, piece).map_err(|e| sftp_err(e, &self.path))?;
            self.sent += piece.len() as u64;
            self.pending.push_back((self.sent, ack));
        }
        Ok(())
    }
    fn checkpoint(&mut self) -> Checkpoint {
        // An error is kept and stops the next write.
        let _ = self.collect();
        Checkpoint { offset: self.acked, state: None }
    }
    async fn suspend(mut self: Box<Self>) -> Result<Checkpoint> {
        let settled = self.settle(0).await;
        let cp = self.checkpoint();
        if settled.is_ok() {
            self.close().await?;
        }
        Ok(cp)
    }
    async fn finish(mut self: Box<Self>) -> Result<()> {
        self.settle(0).await?;
        self.close().await
    }
}
