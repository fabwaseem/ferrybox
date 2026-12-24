// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use super::tls::CertPins;
use super::*;
use futures::StreamExt;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, UNIX_EPOCH};
use suppaftp::list::{ListParser, PosixPexQuery};
use suppaftp::tokio::{AsyncRustlsConnector, AsyncRustlsFtpStream, AsyncRustlsStream, TransferStream};
use suppaftp::types::FileType;
use suppaftp::{FtpError, Mode, Status};
use tokio::io::AsyncWriteExt;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum FtpSecurity {
    /// Upgrade to TLS after connecting (AUTH TLS). The default.
    Explicit,
    /// TLS from the first byte, usually port 990.
    Implicit,
    /// No encryption at all.
    None,
}

#[derive(Clone)]
pub struct FtpConfig {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub security: FtpSecurity,
    pub max_parallel: usize,
}

#[derive(Debug, Clone, Copy, Default)]
struct Features {
    mlst: bool,
    rest: bool,
    mfmt: bool,
}

struct Conn {
    ftp: AsyncRustlsFtpStream,
    _permit: OwnedSemaphorePermit,
}

/// Signed-in connections waiting for work, with the moment they were last used.
type Idle = Arc<Mutex<Vec<(AsyncRustlsFtpStream, Instant)>>>;

pub struct FtpRemote {
    cfg: FtpConfig,
    pins: Arc<dyn CertPins>,
    features: Features,
    idle: Idle,
    slots: Arc<Semaphore>,
}

const STEP: Duration = Duration::from_secs(45);

fn ftp_err(e: FtpError, p: &str) -> AppError {
    match e {
        FtpError::ConnectionError(io) => io.into(),
        FtpError::UnexpectedResponse(r) => {
            let text = r.as_string().unwrap_or_default();
            let text = text.trim_end_matches('.').trim_start_matches(|c: char| c.is_ascii_digit() || c == ' ' || c == '-').to_string();
            match r.status {
                Status::NotLoggedIn | Status::InvalidCredentials => {
                    AppError::new(ErrorKind::AuthFailed, "The server did not accept the user name or password.")
                        .hint("Check them in the site's settings.")
                }
                Status::NotAvailable => AppError::network("The server closed the connection."),
                Status::CannotOpenDataConnection | Status::TransferAborted => {
                    AppError::network("The server could not open a data connection.")
                }
                Status::ExceededStorage | Status::RequestedActionNotTaken => {
                    AppError::new(ErrorKind::NoSpace, "The server has no space left.").hint("Free some space there, then retry.")
                }
                Status::BadCommand | Status::NotImplemented | Status::NotImplementedParameter => {
                    AppError::unsupported("that operation")
                }
                Status::FileUnavailable | Status::RequestFileActionIgnored => {
                    let low = text.to_lowercase();
                    if low.contains("no such") || low.contains("not found") || low.contains("not exist") {
                        AppError::not_found(p)
                    } else {
                        AppError::new(ErrorKind::PermissionDenied, format!("The server refused access to “{p}”: {text}."))
                            .hint("Check that it exists and that your account may change it.")
                    }
                }
                _ => AppError::new(ErrorKind::Internal, format!("The server reported a problem with “{p}”: {text}.")),
            }
        }
        FtpError::BadResponse => AppError::network("The server sent an answer that makes no sense."),
        other => AppError::network(format!("The FTP connection failed: {other}.")),
    }
}

/// A line break in a name would let it smuggle in a second FTP command.
fn safe(p: &str) -> Result<&str> {
    if p.contains(['\r', '\n']) {
        return Err(AppError::invalid("FTP cannot handle names that contain line breaks."));
    }
    Ok(p)
}

async fn timed<T>(f: impl Future<Output = Result<T, FtpError>>) -> Result<T, FtpError> {
    match tokio::time::timeout(STEP, f).await {
        Ok(r) => r,
        Err(_) => Err(FtpError::ConnectionError(std::io::ErrorKind::TimedOut.into())),
    }
}

async fn dial(cfg: &FtpConfig, pins: &Arc<dyn CertPins>) -> Result<AsyncRustlsFtpStream> {
    let addr = (cfg.host.as_str(), cfg.port);
    let slow = |_| {
        AppError::new(ErrorKind::Timeout, format!("{} did not answer.", cfg.host)).hint("Check the address and port, and any firewall.")
    };
    let limit = Duration::from_secs(20);
    let mut ftp = if cfg.security == FtpSecurity::None {
        tokio::time::timeout(limit, AsyncRustlsFtpStream::connect(addr)).await.map_err(slow)?.map_err(|e| ftp_err(e, "/"))?
    } else {
        let (tls, refused) = tls::client_config(pins.pinned(&cfg.host, cfg.port))
            .map_err(|e| AppError::internal(format!("Secure connections could not be set up: {e}")))?;
        let connector = AsyncRustlsConnector::from(tokio_rustls::TlsConnector::from(Arc::new(tls)));
        let secure = async {
            if cfg.security == FtpSecurity::Implicit {
                AsyncRustlsFtpStream::connect_secure_implicit(addr, connector, &cfg.host).await
            } else {
                AsyncRustlsFtpStream::connect(addr).await?.into_secure(connector, &cfg.host).await
            }
        };
        match tokio::time::timeout(limit, secure).await.map_err(slow)? {
            Ok(f) => f,
            Err(e) => {
                if let Some(r) = refused.lock().unwrap_or_else(PoisonError::into_inner).take() {
                    pins.offered(&cfg.host, cfg.port, &r.fingerprint);
                    return Err(AppError::new(
                        ErrorKind::CertUntrusted,
                        format!("{} does not trust the certificate of {}.", crate::platform::SYSTEM, cfg.host),
                    )
                    .hint("This is normal for a self-signed certificate. Compare the fingerprint with the server's owner before you trust it.")
                    .data(serde_json::json!({
                        "host": cfg.host, "port": cfg.port, "fingerprint": r.fingerprint,
                        "previous": r.previous, "reason": r.reason,
                    })));
                }
                return Err(match e {
                    FtpError::UnexpectedResponse(_) => {
                        AppError::new(ErrorKind::Unsupported, format!("{} does not offer encrypted FTP.", cfg.host))
                            .hint("If you accept the risk, set encryption to “None” in the site's settings.")
                    }
                    e => ftp_err(e, "/"),
                });
            }
        }
    };
    timed(ftp.login(&cfg.user, &cfg.password)).await.map_err(|e| ftp_err(e, "/"))?;
    ftp.set_mode(if cfg.host.contains(':') { Mode::ExtendedPassive } else { Mode::Passive });
    // Servers behind a router often announce an address nobody can reach.
    ftp.set_passive_nat_workaround(true);
    timed(ftp.transfer_type(FileType::Binary)).await.map_err(|e| ftp_err(e, "/"))?;
    Ok(ftp)
}

impl FtpRemote {
    pub async fn connect(cfg: FtpConfig, pins: Arc<dyn CertPins>) -> Result<Self> {
        let mut ftp = dial(&cfg, &pins).await?;
        let mut features = Features::default();
        if let Ok(f) = timed(ftp.feat()).await {
            let has = |n: &str| f.keys().any(|k| k.split_whitespace().next().is_some_and(|k| k.eq_ignore_ascii_case(n)));
            features = Features { mlst: has("MLST") || has("MLSD"), rest: has("REST"), mfmt: has("MFMT") };
            if has("UTF8") {
                let _ = timed(ftp.opts("UTF8", Some("ON"))).await;
            }
        }
        // Copying within one server needs two connections per transfer, and one more
        // keeps folders browsable meanwhile. Normal use stays far below this.
        let slots = Arc::new(Semaphore::new(cfg.max_parallel.max(1) * 2 + 1));
        Ok(Self { cfg, pins, features, idle: Arc::new(Mutex::new(vec![(ftp, Instant::now())])), slots })
    }

    async fn conn(&self) -> Result<Conn> {
        let permit = self.slots.clone().acquire_owned().await.map_err(|_| AppError::network("The connection was closed."))?;
        loop {
            let Some((mut ftp, used)) = self.idle.lock().unwrap_or_else(PoisonError::into_inner).pop() else { break };
            // Servers drop idle connections without telling anyone.
            if used.elapsed() < Duration::from_secs(10)
                || tokio::time::timeout(Duration::from_secs(5), ftp.noop()).await.is_ok_and(|r| r.is_ok()) {
                return Ok(Conn { ftp, _permit: permit });
            }
        }
        Ok(Conn { ftp: dial(&self.cfg, &self.pins).await?, _permit: permit })
    }

    fn give_back(idle: &Idle, conn: Conn) {
        idle.lock().unwrap_or_else(PoisonError::into_inner).push((conn.ftp, Instant::now()));
    }

    /// Keep the connection after a plain refusal, drop it after anything else.
    fn after<T>(&self, conn: Conn, r: Result<T, FtpError>, p: &str) -> Result<T> {
        if matches!(&r, Ok(_) | Err(FtpError::UnexpectedResponse(_)))
            && !matches!(&r, Err(FtpError::UnexpectedResponse(x)) if x.status == Status::NotAvailable)
        {
            Self::give_back(&self.idle, conn);
        }
        r.map_err(|e| ftp_err(e, p))
    }
}

/// `type=file;size=3;modify=20260102030405;UNIX.mode=0644; name`
fn parse_facts(line: &str, dir: Option<&str>) -> Option<Entry> {
    let line = line.trim_end_matches(['\r', '\n']);
    let (facts, name) = line.trim_start_matches(' ').split_once(' ')?;
    let base = name.rsplit('/').next().unwrap_or(name);
    if base == "." || base == ".." || base.is_empty() && dir.is_some() {
        return None;
    }
    let full = dir.map_or_else(|| name.to_string(), |d| path::join(d, base));
    let mut e = Entry::new(&full, EntryKind::File);
    for fact in facts.split(';') {
        let Some((k, v)) = fact.split_once('=') else { continue };
        match k.to_ascii_lowercase().as_str() {
            "type" => {
                let v = v.to_ascii_lowercase();
                match v.as_str() {
                    "file" => {}
                    "dir" => e.kind = EntryKind::Dir,
                    "cdir" | "pdir" if dir.is_some() => return None,
                    "cdir" | "pdir" => e.kind = EntryKind::Dir,
                    v if v.starts_with("os.unix=slink") || v.starts_with("os.unix=symlink") => e.kind = EntryKind::Symlink,
                    _ => e.kind = EntryKind::Other,
                }
            }
            "size" => e.size = v.parse().ok(),
            "modify" => e.mtime = parse_stamp(v),
            "unix.mode" => e.mode = u32::from_str_radix(v, 8).ok().map(|m| m & 0o7777),
            "unix.owner" | "unix.ownername" => e.owner = Some(v.into()),
            "unix.uid" if e.owner.is_none() => e.owner = Some(v.into()),
            "unix.group" | "unix.groupname" => e.group = Some(v.into()),
            "unix.gid" if e.group.is_none() => e.group = Some(v.into()),
            _ => {}
        }
    }
    if e.kind == EntryKind::Dir {
        e.size = None;
    }
    Some(e)
}

fn parse_stamp(v: &str) -> Option<i64> {
    let t = chrono::NaiveDateTime::parse_from_str(v.get(..14)?, "%Y%m%d%H%M%S").ok()?;
    let frac: i64 = v.get(15..).and_then(|f| format!("{f:0<3}").get(..3)?.parse().ok()).unwrap_or(0);
    Some(t.and_utc().timestamp_millis() + frac)
}

fn parse_list(line: &str, dir: &str) -> Option<Entry> {
    let f = ListParser::parse_posix(line).or_else(|_| ListParser::parse_dos(line)).ok()?;
    if f.name() == "." || f.name() == ".." || f.name().contains('/') {
        return None;
    }
    let kind = if f.is_symlink() {
        EntryKind::Symlink
    } else if f.is_directory() {
        EntryKind::Dir
    } else {
        EntryKind::File
    };
    let mut e = Entry::new(&path::join(dir, f.name()), kind);
    e.size = f.is_file().then_some(f.size() as u64);
    e.mtime = f.modified().duration_since(UNIX_EPOCH).ok().map(|d| d.as_millis() as i64).filter(|t| *t > 0);
    if line.starts_with(['-', 'd', 'l']) {
        let bits = |q: PosixPexQuery| u32::from(f.can_read(q)) * 4 + u32::from(f.can_write(q)) * 2 + u32::from(f.can_execute(q));
        e.mode = Some(bits(PosixPexQuery::Owner) * 64 + bits(PosixPexQuery::Group) * 8 + bits(PosixPexQuery::Others));
        let mut cols = line.split_whitespace().skip(2);
        e.owner = cols.next().map(str::to_string);
        e.group = cols.next().map(str::to_string);
    }
    Some(e)
}

#[async_trait]
impl Remote for FtpRemote {
    fn caps(&self) -> Caps {
        Caps {
            resume_upload: self.features.rest,
            temp_rename: true,
            // RNTO over an existing file works on some servers and fails on others.
            atomic_replace: false,
            chmod: true,
            set_mtime: self.features.mfmt,
            presign: false,
            object_metadata: false,
            // Old-style listings only show minutes.
            mtime_slack_ms: if self.features.mlst { 1000 } else { 60_000 },
            max_parallel: self.cfg.max_parallel,
        }
    }

    async fn home(&self) -> Result<String> {
        let mut c = self.conn().await?;
        let r = timed(c.ftp.pwd()).await;
        path::normalize(&self.after(c, r, "/")?, false)
    }

    async fn list(&self, dir: &str) -> Result<Vec<Entry>> {
        let mut c = self.conn().await?;
        if self.features.mlst {
            let r = timed(c.ftp.mlsd(Some(safe(dir)?))).await;
            let lines = self.after(c, r, dir)?;
            return Ok(lines.iter().filter_map(|l| parse_facts(l, Some(dir))).collect());
        }
        // LIST with a path breaks on spaces for some servers, so go there first.
        let r = async {
            timed(c.ftp.cwd(safe(dir).map_err(|_| FtpError::BadResponse)?)).await?;
            timed(c.ftp.list(Some("-a"))).await
        }
        .await;
        let lines = self.after(c, r, dir)?;
        Ok(lines.iter().filter_map(|l| parse_list(l, dir)).collect())
    }

    async fn stat(&self, p: &str) -> Result<Option<Entry>> {
        if path::is_root(p) {
            return Ok(Some(Entry::new("/", EntryKind::Dir)));
        }
        if self.features.mlst {
            let mut c = self.conn().await?;
            let r = timed(c.ftp.mlst(Some(safe(p)?))).await;
            return match self.after(c, r, p) {
                Ok(line) => Ok(parse_facts(line.trim(), None).map(|mut e| {
                    e.path = p.to_string();
                    e.name = path::name(p).to_string();
                    e
                })),
                Err(e) if matches!(e.kind, ErrorKind::NotFound | ErrorKind::PermissionDenied) => Ok(None),
                Err(e) => Err(e),
            };
        }
        let parent = path::parent(p);
        match self.list(&parent).await {
            Ok(all) => {
                if let Some(e) = all.into_iter().find(|e| e.path == p) {
                    return Ok(Some(e));
                }
                // Some servers leave dot files out of listings, our partial files among them.
                let mut c = self.conn().await?;
                let r = timed(c.ftp.size(safe(p)?)).await;
                Ok(self.after(c, r, p).ok().map(|n| {
                    let mut e = Entry::new(p, EntryKind::File);
                    e.size = Some(n as u64);
                    e
                }))
            }
            Err(e) if matches!(e.kind, ErrorKind::NotFound | ErrorKind::PermissionDenied) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn mkdir(&self, p: &str) -> Result<()> {
        let mut c = self.conn().await?;
        let r = timed(c.ftp.mkdir(safe(p)?)).await;
        self.after(c, r, p)
    }
    async fn remove_file(&self, p: &str) -> Result<()> {
        let mut c = self.conn().await?;
        let r = timed(c.ftp.rm(safe(p)?)).await;
        self.after(c, r, p)
    }
    async fn remove_dir(&self, p: &str) -> Result<()> {
        let mut c = self.conn().await?;
        let r = timed(c.ftp.rmdir(safe(p)?)).await;
        self.after(c, r, p)
    }

    async fn rename(&self, from: &str, to: &str, _replace: bool) -> Result<()> {
        if self.stat(to).await?.is_some() {
            return Err(AppError::new(ErrorKind::AlreadyExists, format!("“{}” already exists.", path::name(to))));
        }
        let mut c = self.conn().await?;
        let r = timed(c.ftp.rename(safe(from)?, safe(to)?)).await;
        self.after(c, r, from)
    }

    async fn read(&self, p: &str, offset: u64, len: Option<u64>) -> Result<ByteStream> {
        let mut c = self.conn().await?;
        let start = usize::try_from(offset).map_err(|_| AppError::unsupported("files this large"))?;
        let opened = async {
            timed(c.ftp.resume_transfer(start)).await?;
            timed(c.ftp.retr_as_stream(safe(p).map_err(|_| FtpError::BadResponse)?)).await
        }
        .await;
        let data = match opened {
            Ok(d) => d,
            Err(e) => return self.after(c, Err(e), p),
        };
        let state = Some((data, c, self.idle.clone(), len.unwrap_or(u64::MAX), p.to_string()));
        Ok(futures::stream::unfold(state, |state| async move {
            let (mut data, conn, idle, left, p) = state?;
            // Only a transfer that ran to its natural end leaves a reusable connection.
            if left == 0 {
                return None;
            }
            let mut buf = bytes::BytesMut::with_capacity(128 * 1024);
            let read = tokio::time::timeout(STEP, tokio::io::AsyncReadExt::read_buf(&mut data, &mut buf)).await;
            match read {
                Ok(Ok(0)) => match timed(data.finish()).await {
                    Ok(()) => {
                        FtpRemote::give_back(&idle, conn);
                        None
                    }
                    Err(e) => Some((Err(ftp_err(e, &p)), None)),
                },
                Ok(Ok(_)) => {
                    buf.truncate(usize::try_from(left).unwrap_or(usize::MAX).min(buf.len()));
                    let left = left - buf.len() as u64;
                    Some((Ok(buf.freeze()), Some((data, conn, idle, left, p))))
                }
                Ok(Err(e)) => Some((Err(e.into()), None)),
                Err(_) => Some((Err(AppError::new(ErrorKind::Timeout, "The server stopped sending data.")), None)),
            }
        })
        .boxed())
    }

    async fn open_write(&self, p: &str, resume: Option<Checkpoint>, _meta: WriteMeta) -> Result<OpenedWriter> {
        let mut start = 0;
        if let Some(cp) = resume.filter(|c| c.offset > 0 && self.features.rest) {
            // Only the server knows how much of the last attempt really arrived.
            start = self.stat(p).await?.and_then(|e| e.size).unwrap_or(0).min(cp.offset);
        }
        let mut c = self.conn().await?;
        let at = usize::try_from(start).map_err(|_| AppError::unsupported("files this large"))?;
        let opened = async {
            timed(c.ftp.resume_transfer(at)).await?;
            timed(c.ftp.put_with_stream(safe(p).map_err(|_| FtpError::BadResponse)?)).await
        }
        .await;
        match opened {
            Ok(data) => Ok(OpenedWriter {
                writer: Box::new(FtpWriter { data, conn: c, idle: self.idle.clone(), path: p.to_string(), written: start }),
                start,
            }),
            Err(e) => self.after(c, Err(e), p),
        }
    }

    async fn set_mode(&self, p: &str, mode: u32) -> Result<()> {
        let mut c = self.conn().await?;
        let r = timed(c.ftp.site(format!("CHMOD {:03o} {}", mode & 0o7777, safe(p)?))).await;
        self.after(c, r, p).map(|_| ())
    }

    async fn set_mtime(&self, p: &str, mtime_ms: i64) -> Result<()> {
        if !self.features.mfmt {
            return Ok(());
        }
        let Some(t) = chrono::DateTime::from_timestamp_millis(mtime_ms) else { return Ok(()) };
        let mut c = self.conn().await?;
        let r = timed(c.ftp.custom_command(format!("MFMT {} {}", t.format("%Y%m%d%H%M%S"), safe(p)?), &[Status::File])).await;
        self.after(c, r, p).map(|_| ())
    }
}

struct FtpWriter {
    data: TransferStream<AsyncRustlsStream>,
    conn: Conn,
    idle: Idle,
    path: String,
    written: u64,
}

#[async_trait]
impl RemoteWriter for FtpWriter {
    async fn write(&mut self, chunk: Bytes) -> Result<()> {
        tokio::time::timeout(STEP, self.data.write_all(&chunk))
            .await
            .map_err(|_| AppError::new(ErrorKind::Timeout, "The server stopped accepting data."))??;
        self.written += chunk.len() as u64;
        Ok(())
    }
    /// An upper bound; `open_write` asks the server for the real size.
    fn checkpoint(&mut self) -> Checkpoint {
        Checkpoint { offset: self.written, state: None }
    }
    async fn suspend(mut self: Box<Self>) -> Result<Checkpoint> {
        let cp = self.checkpoint();
        if timed(self.data.finish()).await.is_ok() {
            FtpRemote::give_back(&self.idle, self.conn);
        }
        Ok(cp)
    }
    async fn finish(self: Box<Self>) -> Result<()> {
        timed(self.data.finish()).await.map_err(|e| ftp_err(e, &self.path))?;
        FtpRemote::give_back(&self.idle, self.conn);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_machine_listings() {
        let e = parse_facts("type=file;size=1234;modify=20260102030405.678;UNIX.mode=0640;UNIX.owner=www; my file.txt", Some("/a")).unwrap();
        assert_eq!((e.path.as_str(), e.size, e.mode), ("/a/my file.txt", Some(1234), Some(0o640)));
        assert_eq!(e.mtime, Some(1767323045678));
        assert!(parse_facts("type=cdir;modify=20260102030405; .", Some("/a")).is_none());
        assert_eq!(parse_facts("Type=dir;Modify=20260102030405; sub", Some("/")).unwrap().kind, EntryKind::Dir);
    }

    #[test]
    fn reads_classic_listings() {
        let e = parse_list("-rw-r--r--   1 www  staff   512 Jan  2  2024 index.html", "/w").unwrap();
        assert_eq!((e.path.as_str(), e.size, e.mode, e.owner.as_deref()), ("/w/index.html", Some(512), Some(0o644), Some("www")));
        let d = parse_list("04-08-24  03:09PM       <DIR>          docs", "/").unwrap();
        assert_eq!(d.kind, EntryKind::Dir);
    }

    #[test]
    fn refuses_command_injection() {
        assert!(safe("/a\r\nDELE b").is_err());
    }
}
