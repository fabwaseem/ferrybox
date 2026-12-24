// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! The risky part: files must arrive whole or not at all, on every protocol,
//! through lost connections, pauses, restarts and crashes.

mod external;
mod support;

use ferrybox_lib::core::engine::*;
use ferrybox_lib::core::limiter::Limiter;
use ferrybox_lib::core::remote::ftp::{FtpConfig, FtpRemote, FtpSecurity};
use ferrybox_lib::core::remote::local::{LocalRemote, from_native};
use ferrybox_lib::core::remote::s3::{S3Config, S3Remote};
use ferrybox_lib::core::remote::sftp::{HostKeys, SftpConfig, SftpRemote, SshAuth};
use ferrybox_lib::core::remote::tls::CertPins;
use ferrybox_lib::core::remote::webdav::{DavConfig, DavRemote};
use ferrybox_lib::core::remote::{EntryKind, Remote, mkdir_all, remove_all};
use ferrybox_lib::error::{ErrorKind, Result};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use support::*;
use tokio_util::sync::CancellationToken;

/// Accepts anything once, like a user who says yes.
#[derive(Default)]
struct Keys {
    ssh: Mutex<Vec<String>>,
    tls: Mutex<Option<String>>,
    seen: Mutex<Option<(String, String)>>,
}
impl HostKeys for Keys {
    fn known(&self, _: &str, _: u16) -> Vec<String> {
        self.ssh.lock().unwrap().clone()
    }
    fn offered(&self, _: &str, _: u16, key: &str, fp: &str) {
        *self.seen.lock().unwrap() = Some((key.into(), fp.into()));
    }
}
impl CertPins for Keys {
    fn pinned(&self, _: &str, _: u16) -> Option<String> {
        self.tls.lock().unwrap().clone()
    }
    fn offered(&self, _: &str, _: u16, fp: &str) {
        *self.seen.lock().unwrap() = Some((String::new(), fp.into()));
    }
}

#[derive(Default)]
struct Saver {
    last: Mutex<Option<FileJob>>,
    done: AtomicU64,
    /// Pulls the plug once this many bytes have moved.
    stop_at: Option<(u64, CancellationToken)>,
}
impl Observer for Saver {
    fn progress(&self, done: u64, _: u64) {
        self.done.store(done, Ordering::SeqCst);
        if let Some((n, t)) = &self.stop_at
            && done >= *n
        {
            t.cancel();
        }
    }
    fn save(&self, job: &FileJob) -> Result<()> {
        // Through JSON, as the database does it.
        let raw = serde_json::to_string(job).unwrap();
        *self.last.lock().unwrap() = Some(serde_json::from_str(&raw).unwrap());
        Ok(())
    }
}

const OPT: Options = Options { keep_times: true, verify_content: false };

async fn go(src: &dyn Remote, dst: &dyn Remote, job: &mut FileJob, saver: &Saver, stop: &CancellationToken) -> Result<Outcome> {
    let limiter = Limiter::default();
    Transfer { src, dst, options: OPT, limiter: &limiter, stop, observer: saver }.run(job).await
}
async fn simple(src: &dyn Remote, dst: &dyn Remote, job: &mut FileJob) -> Result<Outcome> {
    go(src, dst, job, &Saver::default(), &CancellationToken::new()).await
}
fn job(src: &str, dst: &str, rule: ConflictRule) -> FileJob {
    FileJob { src_path: src.into(), dst_path: dst.into(), rule, tag: "t1".into(), ..Default::default() }
}

struct Rig {
    _tmp: tempfile::TempDir,
    here: PathBuf,
    /// The folder the server serves, seen from the disk.
    there: PathBuf,
    base: String,
    remote: Arc<dyn Remote>,
    breaker: Option<Breaker>,
    _server: Option<Server>,
    _kid: Option<external::Kid>,
    connect: Box<dyn Fn() -> futures::future::BoxFuture<'static, Arc<dyn Remote>> + Send + Sync>,
}

impl Rig {
    fn local(&self, name: &str) -> String {
        from_native(&self.here.join(name)).unwrap()
    }
    fn far(&self, name: &str) -> String {
        format!("{}/{name}", self.base)
    }
    fn leftovers(&self) -> Vec<String> {
        fn walk(d: &Path, out: &mut Vec<String>) {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let n = e.file_name().to_string_lossy().into_owned();
                if n.contains(".ferry") {
                    out.push(n);
                } else if e.path().is_dir() {
                    walk(&e.path(), out);
                }
            }
        }
        let mut out = vec![];
        walk(&self.here, &mut out);
        walk(&self.there, &mut out);
        out
    }
}

fn folders() -> (tempfile::TempDir, PathBuf, PathBuf) {
    let t = scratch(env!("CARGO_TARGET_TMPDIR"));
    let (a, b) = (t.path().join("here"), t.path().join("there"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    (t, a, b)
}

async fn sftp_rig(posix_rename: bool) -> Rig {
    let (tmp, here, there) = folders();
    let server = sftp(&there, 0, SftpOptions { posix_rename, ..Default::default() }).await;
    let breaker = Breaker::new(server.port).await;
    let (port, keys) = (breaker.port, Arc::new(Keys::default()));
    let connect = Box::new(move || {
        let keys = keys.clone();
        Box::pin(async move {
            let cfg = SftpConfig {
                host: "127.0.0.1".into(),
                port,
                user: USER.into(),
                auth: SshAuth::Password(PASSWORD.into()),
                max_parallel: 4,
            };
            if let Err(e) = SftpRemote::connect(cfg.clone(), keys.clone()).await {
                assert_eq!(e.kind, ErrorKind::HostKeyUnknown, "{e:?}");
                let k = keys.seen.lock().unwrap().take().unwrap();
                keys.ssh.lock().unwrap().push(k.0);
            }
            Arc::new(SftpRemote::connect(cfg, keys).await.unwrap()) as Arc<dyn Remote>
        }) as futures::future::BoxFuture<'static, _>
    });
    let remote = connect().await;
    Rig { _tmp: tmp, here, there, base: String::new(), remote, breaker: Some(breaker), _server: Some(server), _kid: None, connect }
}

async fn ftp_rig(security: FtpSecurity, passive: std::ops::RangeInclusive<u16>) -> Rig {
    let (tmp, here, there) = folders();
    let cert = (security != FtpSecurity::None).then(|| self_signed(tmp.path()));
    let server = ftp(&there, 0, cert, passive).await;
    let (port, keys) = (server.port, Arc::new(Keys::default()));
    let connect = Box::new(move || {
        let keys = keys.clone();
        Box::pin(async move {
            let cfg = FtpConfig {
                host: "127.0.0.1".into(),
                port,
                user: USER.into(),
                password: PASSWORD.into(),
                security,
                max_parallel: 3,
            };
            if security != FtpSecurity::None && keys.tls.lock().unwrap().is_none() {
                let e = FtpRemote::connect(cfg.clone(), keys.clone()).await.err().expect("a self-signed certificate must be refused");
                assert_eq!(e.kind, ErrorKind::CertUntrusted, "{e:?}");
                let k = keys.seen.lock().unwrap().take().unwrap();
                *keys.tls.lock().unwrap() = Some(k.1);
            }
            Arc::new(FtpRemote::connect(cfg, keys).await.unwrap()) as Arc<dyn Remote>
        }) as futures::future::BoxFuture<'static, _>
    });
    let remote = connect().await;
    Rig { _tmp: tmp, here, there, base: String::new(), remote, breaker: None, _server: Some(server), _kid: None, connect }
}

async fn s3_rig(bucket: &'static str) -> Rig {
    let (tmp, here, there) = folders();
    std::fs::create_dir_all(there.join("cargo")).unwrap();
    let server = s3(&there, 0).await;
    let breaker = Breaker::new(server.port).await;
    let port = breaker.port;
    let connect = Box::new(move || {
        Box::pin(async move {
            let cfg = S3Config {
                endpoint: format!("http://127.0.0.1:{port}"),
                region: "us-east-1".into(),
                bucket: bucket.into(),
                access_key: ACCESS_KEY.into(),
                secret_key: SECRET_KEY.into(),
                path_style: true,
                max_parallel: 4,
            };
            Arc::new(S3Remote::connect(cfg).await.unwrap()) as Arc<dyn Remote>
        }) as futures::future::BoxFuture<'static, _>
    });
    let remote = connect().await;
    let there = there.join("cargo");
    let base = if bucket.is_empty() { "/cargo".into() } else { String::new() };
    Rig { _tmp: tmp, here, there, base, remote, breaker: Some(breaker), _server: Some(server), _kid: None, connect }
}

async fn dav_rig() -> Rig {
    let (tmp, here, there) = folders();
    let server = webdav(&there, 0).await;
    let breaker = Breaker::new(server.port).await;
    let port = breaker.port;
    let connect = Box::new(move || {
        Box::pin(async move {
            let cfg = DavConfig { url: format!("http://127.0.0.1:{port}"), user: USER.into(), password: PASSWORD.into(), max_parallel: 4 };
            Arc::new(DavRemote::connect(cfg).await.unwrap()) as Arc<dyn Remote>
        }) as futures::future::BoxFuture<'static, _>
    });
    let remote = connect().await;
    Rig { _tmp: tmp, here, there, base: String::new(), remote, breaker: Some(breaker), _server: Some(server), _kid: None, connect }
}

const NAMES: &[&str] = &["plain.bin", "with space & ünïcode (1).bin", "100% + #1.bin"];

/// Everything a file manager does, on one protocol.
async fn basics(r: &Rig) {
    let far = &*r.remote;
    for (i, name) in NAMES.iter().enumerate() {
        let data = noise(300_000 + i * 77_777, 7 + i as u64);
        std::fs::write(r.here.join(name), &data).unwrap();
        // Up into a folder that does not exist yet.
        let mut up = job(&r.local(name), &r.far(&format!("a b/deep/{name}")), ConflictRule::Ask);
        assert!(matches!(simple(&LocalRemote, far, &mut up).await.unwrap(), Outcome::Done { .. }), "{name}");
        assert_eq!(std::fs::read(r.there.join("a b/deep").join(name)).unwrap(), data, "{name} up");
        let e = far.stat(&r.far(&format!("a b/deep/{name}"))).await.unwrap().unwrap();
        assert_eq!((e.size, e.kind), (Some(data.len() as u64), EntryKind::File));
        // And back.
        let mut down = job(&r.far(&format!("a b/deep/{name}")), &r.local(&format!("back/{name}")), ConflictRule::Ask);
        assert!(matches!(simple(far, &LocalRemote, &mut down).await.unwrap(), Outcome::Done { .. }));
        assert_eq!(std::fs::read(r.here.join("back").join(name)).unwrap(), data, "{name} down");
    }
    let mut names: Vec<_> = far.list(&r.far("a b/deep")).await.unwrap().into_iter().map(|e| e.name).collect();
    names.sort();
    let mut want: Vec<_> = NAMES.iter().map(|s| s.to_string()).collect();
    want.sort();
    assert_eq!(names, want);

    // Reading from the middle, as previews do.
    let data = std::fs::read(r.here.join(NAMES[0])).unwrap();
    let mut s = far.read(&r.far(&format!("a b/deep/{}", NAMES[0])), 100_001, Some(50_000)).await.unwrap();
    let mut got = vec![];
    while let Some(b) = futures::StreamExt::next(&mut s).await {
        got.extend_from_slice(&b.unwrap());
    }
    drop(s);
    assert_eq!(got, &data[100_001..150_001]);

    // An empty file is still a file.
    std::fs::write(r.here.join("empty"), b"").unwrap();
    simple(&LocalRemote, far, &mut job(&r.local("empty"), &r.far("empty"), ConflictRule::Ask)).await.unwrap();
    assert_eq!(std::fs::read(r.there.join("empty")).unwrap(), b"");

    // Overwriting asks first and then really replaces.
    std::fs::write(r.here.join("empty"), b"now with content").unwrap();
    let mut again = job(&r.local("empty"), &r.far("empty"), ConflictRule::Ask);
    assert!(matches!(simple(&LocalRemote, far, &mut again).await.unwrap(), Outcome::NeedsDecision { .. }));
    assert_eq!(std::fs::read(r.there.join("empty")).unwrap(), b"");
    again.rule = ConflictRule::Overwrite;
    assert!(matches!(simple(&LocalRemote, far, &mut again).await.unwrap(), Outcome::Done { .. }));
    assert_eq!(std::fs::read(r.there.join("empty")).unwrap(), b"now with content");
    let mut both = job(&r.local("empty"), &r.far("empty"), ConflictRule::KeepBoth);
    simple(&LocalRemote, far, &mut both).await.unwrap();
    assert_eq!(both.dst_path, r.far("empty (2)"));
    let mut skip = job(&r.local("empty"), &r.far("empty"), ConflictRule::Skip);
    assert!(matches!(simple(&LocalRemote, far, &mut skip).await.unwrap(), Outcome::Skipped { .. }));

    // Rename, refuse to rename over something, delete a whole tree.
    far.rename(&r.far("empty (2)"), &r.far("renamed.txt"), false).await.unwrap();
    assert!(r.there.join("renamed.txt").exists());
    assert_eq!(far.rename(&r.far("renamed.txt"), &r.far("empty"), false).await.unwrap_err().kind, ErrorKind::AlreadyExists);
    far.rename(&r.far("a b"), &r.far("moved"), false).await.unwrap();
    assert_eq!(std::fs::read(r.there.join("moved/deep").join(NAMES[0])).unwrap(), data);
    mkdir_all(far, &r.far("moved/x/y")).await.unwrap();
    let e = far.stat(&r.far("moved")).await.unwrap().unwrap();
    assert_eq!(e.kind, EntryKind::Dir);
    remove_all(far, &e, &CancellationToken::new(), &|_| {}).await.unwrap();
    assert!(far.stat(&r.far("moved")).await.unwrap().is_none());
    assert!(far.stat(&r.far("nothing here")).await.unwrap().is_none());
    assert_eq!(simple(far, &LocalRemote, &mut job(&r.far("gone"), &r.local("gone"), ConflictRule::Ask)).await.unwrap_err().kind, ErrorKind::NotFound);
    assert_eq!(r.leftovers(), Vec::<String>::new());
}

/// Pause part-way, reconnect as after a restart, finish, compare every byte.
async fn pause_and_resume(r: &Rig, len: usize, must_resume: bool) {
    let data = noise(len, 99);
    std::fs::write(r.here.join("big.bin"), &data).unwrap();
    std::fs::write(r.there.join("big.bin"), b"the old version").unwrap();
    let stop = CancellationToken::new();
    let saver = Saver { stop_at: Some((len as u64 * 6 / 10, stop.clone())), ..Default::default() };
    let mut up = job(&r.local("big.bin"), &r.far("big.bin"), ConflictRule::Overwrite);
    assert!(matches!(go(&LocalRemote, &*r.remote, &mut up, &saver, &stop).await.unwrap(), Outcome::Stopped));
    assert_eq!(std::fs::read(r.there.join("big.bin")).unwrap(), b"the old version", "the target must stay whole until the end");

    let mut later = saver.last.lock().unwrap().clone().unwrap();
    let again = (r.connect)().await;
    if must_resume {
        assert!(later.checkpoint.offset > 0);
    }
    let first = later.checkpoint.offset;
    let saver = Saver::default();
    let limiter = Limiter::default();
    let watch = FirstProgress { inner: &saver, first: Mutex::new(None) };
    let t = Transfer { src: &LocalRemote, dst: &*again, options: OPT, limiter: &limiter, stop: &CancellationToken::new(), observer: &watch };
    assert!(matches!(t.run(&mut later).await.unwrap(), Outcome::Done { .. }));
    if must_resume {
        assert_eq!(watch.first.lock().unwrap().unwrap(), first, "it must continue, not start over");
    }
    assert!(std::fs::read(r.there.join("big.bin")).unwrap() == data);

    // The same for downloads.
    let stop = CancellationToken::new();
    let saver = Saver { stop_at: Some((len as u64 / 2, stop.clone())), ..Default::default() };
    let mut down = job(&r.far("big.bin"), &r.local("copy.bin"), ConflictRule::Ask);
    assert!(matches!(go(&*again, &LocalRemote, &mut down, &saver, &stop).await.unwrap(), Outcome::Stopped));
    assert!(!r.here.join("copy.bin").exists());
    let mut later = saver.last.lock().unwrap().clone().unwrap();
    assert!(later.checkpoint.offset > 0);
    simple(&*again, &LocalRemote, &mut later).await.unwrap();
    assert!(std::fs::read(r.here.join("copy.bin")).unwrap() == data);
    assert_eq!(r.leftovers(), Vec::<String>::new());
}

struct FirstProgress<'a> {
    inner: &'a Saver,
    first: Mutex<Option<u64>>,
}
impl Observer for FirstProgress<'_> {
    fn progress(&self, d: u64, s: u64) {
        self.first.lock().unwrap().get_or_insert(d);
        self.inner.progress(d, s);
    }
    fn save(&self, j: &FileJob) -> Result<()> {
        self.inner.save(j)
    }
}

/// Cut the line several times during one upload and one download.
async fn cut_lines(r: &Rig, len: usize) {
    let data = noise(len, 5);
    std::fs::write(r.here.join("cut.bin"), &data).unwrap();
    for (src_local, name) in [(true, "cut.bin"), (false, "cut-back.bin")] {
        let mut j = if src_local {
            job(&r.local("cut.bin"), &r.far("cut.bin"), ConflictRule::Ask)
        } else {
            job(&r.far("cut.bin"), &r.local(name), ConflictRule::Ask)
        };
        let before = r.breaker.as_ref().unwrap().cuts();
        for round in 0..12 {
            let far = (r.connect)().await;
            if round < 3 {
                r.breaker.as_ref().unwrap().cut_after(len as u64 / 4);
            }
            let result = if src_local { simple(&LocalRemote, &*far, &mut j).await } else { simple(&*far, &LocalRemote, &mut j).await };
            match result {
                Ok(o) => {
                    assert!(matches!(o, Outcome::Done { .. }), "{o:?}");
                    break;
                }
                Err(e) => {
                    assert!(e.is_connection(), "a lost line must be reported as one: {e:?}");
                    let target = if src_local { r.there.join("cut.bin") } else { r.here.join(name) };
                    assert!(!target.exists(), "nothing may appear before it is complete");
                    // The queue waits as well, and longer.
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                }
            }
        }
        // Some lines are picked up again inside the HTTP client without an error.
        assert!(r.breaker.as_ref().unwrap().cuts() > before, "the test must really have cut something");
        let got = std::fs::read(if src_local { r.there.join("cut.bin") } else { r.here.join(name) }).unwrap();
        assert!(got == data);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn sftp_basics() {
    basics(&sftp_rig(true).await).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn sftp_basics_without_atomic_rename() {
    basics(&sftp_rig(false).await).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn sftp_resume() {
    pause_and_resume(&sftp_rig(true).await, 9_000_001, true).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn sftp_lost_lines() {
    cut_lines(&sftp_rig(true).await, 8_000_003).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn ftp_basics() {
    basics(&ftp_rig(FtpSecurity::None, 42000..=42049).await).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn ftp_resume() {
    pause_and_resume(&ftp_rig(FtpSecurity::None, 42050..=42099).await, 9_000_001, false).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn ftps_basics() {
    basics(&ftp_rig(FtpSecurity::Explicit, 42100..=42149).await).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn ftps_resume() {
    pause_and_resume(&ftp_rig(FtpSecurity::Explicit, 42150..=42199).await, 9_000_001, false).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn s3_basics() {
    basics(&s3_rig("cargo").await).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn s3_basics_across_buckets() {
    let r = s3_rig("").await;
    assert_eq!(r.remote.list("/").await.unwrap()[0].path, "/cargo");
    basics(&r).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn s3_multipart_resume() {
    pause_and_resume(&s3_rig("cargo").await, 45_000_001, true).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn s3_lost_lines() {
    // The S3 client retries single parts itself, so downloads show the cut.
    let r = s3_rig("cargo").await;
    let data = noise(30_000_001, 5);
    std::fs::write(r.here.join("cut.bin"), &data).unwrap();
    r.breaker.as_ref().unwrap().cut_after(12_000_000);
    let mut j = job(&r.local("cut.bin"), &r.far("cut.bin"), ConflictRule::Ask);
    while !matches!(simple(&LocalRemote, &*r.remote, &mut j).await, Ok(Outcome::Done { .. })) {}
    assert!(std::fs::read(r.there.join("cut.bin")).unwrap() == data);
}
#[tokio::test(flavor = "multi_thread")]
async fn webdav_basics() {
    basics(&dav_rig().await).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn webdav_restarts_uploads() {
    pause_and_resume(&dav_rig().await, 9_000_001, false).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn webdav_lost_lines() {
    cut_lines(&dav_rig().await, 8_000_003).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn server_to_server() {
    let (a, b) = (sftp_rig(true).await, s3_rig("cargo").await);
    let data = noise(12_000_000, 3);
    std::fs::write(a.there.join("x.bin"), &data).unwrap();
    simple(&*a.remote, &*b.remote, &mut job("/x.bin", "/in/x.bin", ConflictRule::Ask)).await.unwrap();
    assert!(std::fs::read(b.there.join("in/x.bin")).unwrap() == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_source_is_never_stitched_together() {
    let r = sftp_rig(true).await;
    let len = 6_000_000;
    std::fs::write(r.here.join("f"), noise(len, 1)).unwrap();
    let stop = CancellationToken::new();
    let saver = Saver { stop_at: Some((3_000_000, stop.clone())), ..Default::default() };
    let mut j = job(&r.local("f"), &r.far("f"), ConflictRule::Ask);
    go(&LocalRemote, &*r.remote, &mut j, &saver, &stop).await.unwrap();
    assert!(j.checkpoint.offset > 0);
    // Same size, other content, later date.
    let fresh = noise(len, 2);
    std::fs::write(r.here.join("f"), &fresh).unwrap();
    let f = std::fs::OpenOptions::new().write(true).open(r.here.join("f")).unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(60)).unwrap();
    drop(f);
    simple(&LocalRemote, &*r.remote, &mut j).await.unwrap();
    assert!(std::fs::read(r.there.join("f")).unwrap() == fresh);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_damaged_partial_file_is_not_continued() {
    let r = sftp_rig(true).await;
    let data = noise(6_000_000, 1);
    std::fs::write(r.here.join("f"), &data).unwrap();
    let stop = CancellationToken::new();
    let saver = Saver { stop_at: Some((3_000_000, stop.clone())), ..Default::default() };
    let mut j = job(&r.local("f"), &r.far("f"), ConflictRule::Ask);
    go(&LocalRemote, &*r.remote, &mut j, &saver, &stop).await.unwrap();
    let temp = r.there.join(".f.t1.ferrypart");
    let n = std::fs::metadata(&temp).unwrap().len() as usize;
    let mut bad = std::fs::read(&temp).unwrap();
    bad[n - 100] ^= 0xff;
    std::fs::write(&temp, bad).unwrap();
    simple(&LocalRemote, &*r.remote, &mut j).await.unwrap();
    assert!(std::fs::read(r.there.join("f")).unwrap() == data);
}

/// After a lost line the server can hold more than it confirmed, possibly with
/// a hole, because writes travel side by side.
#[tokio::test(flavor = "multi_thread")]
async fn unconfirmed_data_is_kept_only_as_far_as_it_is_right() {
    let r = sftp_rig(true).await;
    let data = noise(6_000_000, 1);
    std::fs::write(r.here.join("f"), &data).unwrap();
    for hole in [false, true] {
        let _ = std::fs::remove_file(r.there.join("f"));
        let stop = CancellationToken::new();
        let saver = Saver { stop_at: Some((2_000_000, stop.clone())), ..Default::default() };
        let mut j = job(&r.local("f"), &r.far("f"), ConflictRule::Ask);
        go(&LocalRemote, &*r.remote, &mut j, &saver, &stop).await.unwrap();
        let confirmed = j.checkpoint.offset as usize;
        let mut more = data[..confirmed + 1_500_000].to_vec();
        if hole {
            more[confirmed + 700_000..confirmed + 800_000].fill(0);
        }
        std::fs::write(r.there.join(".f.t1.ferrypart"), more).unwrap();
        // Stop at once, to see where it went on.
        let stop = CancellationToken::new();
        stop.cancel();
        go(&LocalRemote, &*r.remote, &mut j, &Saver::default(), &stop).await.unwrap();
        let gained = j.checkpoint.offset as usize - confirmed;
        if hole {
            assert!((600_000..=700_000).contains(&gained), "{gained}");
        } else {
            assert_eq!(gained, 1_500_000);
        }
        simple(&LocalRemote, &*r.remote, &mut j).await.unwrap();
        assert!(std::fs::read(r.there.join("f")).unwrap() == data, "hole: {hole}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_target_that_changes_meanwhile_is_not_overwritten() {
    let r = sftp_rig(true).await;
    std::fs::write(r.here.join("f"), noise(6_000_000, 1)).unwrap();
    let stop = CancellationToken::new();
    let saver = Saver { stop_at: Some((3_000_000, stop.clone())), ..Default::default() };
    let mut j = job(&r.local("f"), &r.far("f"), ConflictRule::Ask);
    go(&LocalRemote, &*r.remote, &mut j, &saver, &stop).await.unwrap();
    std::fs::write(r.there.join("f"), b"a colleague was faster").unwrap();
    assert!(matches!(simple(&LocalRemote, &*r.remote, &mut j).await.unwrap(), Outcome::NeedsDecision { .. }));
    assert_eq!(std::fs::read(r.there.join("f")).unwrap(), b"a colleague was faster");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_crash_while_renaming_is_repaired() {
    // Without atomic rename the old file is set aside first. Try every point a
    // crash could leave behind.
    let new = b"new version";
    for (temp, target, backup) in [
        (true, Some(&b"old"[..]), false),
        (true, None, true),
        (false, Some(&new[..]), true),
        (false, Some(&new[..]), false),
        (false, None, true),
    ] {
        let r = sftp_rig(false).await;
        std::fs::write(r.here.join("f"), new).unwrap();
        let src = LocalRemote.stat(&r.local("f")).await.unwrap().unwrap();
        let mut j = job(&r.local("f"), &r.far("f"), ConflictRule::Overwrite);
        j.source = Some(src.fingerprint());
        j.phase = Phase::Committing;
        j.checkpoint.offset = new.len() as u64;
        if temp {
            std::fs::write(r.there.join(".f.t1.ferrypart"), new).unwrap();
        }
        if let Some(t) = target {
            std::fs::write(r.there.join("f"), t).unwrap();
        }
        if backup {
            std::fs::write(r.there.join(".f.t1.ferryold"), b"old").unwrap();
        }
        assert!(matches!(simple(&LocalRemote, &*r.remote, &mut j).await.unwrap(), Outcome::Done { .. }));
        assert_eq!(std::fs::read(r.there.join("f")).unwrap(), new, "temp {temp} target {target:?} backup {backup}");
        assert_eq!(r.leftovers(), Vec::<String>::new());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn cancelling_removes_partial_data() {
    for r in [sftp_rig(true).await, s3_rig("cargo").await] {
        std::fs::write(r.here.join("f"), noise(45_000_000, 1)).unwrap();
        let stop = CancellationToken::new();
        let saver = Saver { stop_at: Some((30_000_000, stop.clone())), ..Default::default() };
        let mut j = job(&r.local("f"), &r.far("f"), ConflictRule::Ask);
        go(&LocalRemote, &*r.remote, &mut j, &saver, &stop).await.unwrap();
        assert!(j.checkpoint.offset > 0);
        cleanup(&*r.remote, &j).await.unwrap();
        assert_eq!(r.leftovers(), Vec::<String>::new());
        assert!(!r.there.join("f").exists());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_changed_host_key_stops_everything() {
    let (_t, _, there) = folders();
    let keys = Arc::new(Keys::default());
    let cfg = |port| SftpConfig {
        host: "127.0.0.1".into(),
        port,
        user: USER.into(),
        auth: SshAuth::Password(PASSWORD.into()),
        max_parallel: 4,
    };
    let s = sftp(&there, 0, SftpOptions::default()).await;
    let e = SftpRemote::connect(cfg(s.port), keys.clone()).await.err().unwrap();
    assert_eq!(e.kind, ErrorKind::HostKeyUnknown);
    let seen = keys.seen.lock().unwrap().take().unwrap();
    assert_eq!(e.data.unwrap()["fingerprint"], seen.1);
    keys.ssh.lock().unwrap().push(seen.0);
    SftpRemote::connect(cfg(s.port), keys.clone()).await.unwrap();
    // Another machine answers under the same name.
    let evil = sftp(&there, 0, SftpOptions::default()).await;
    let e = SftpRemote::connect(cfg(evil.port), keys.clone()).await.err().unwrap();
    assert_eq!(e.kind, ErrorKind::HostKeyChanged);
    assert_eq!(e.data.unwrap()["previous"][0], seen.1);
}

/// Only a server that says no may be reported as one; a lost line is tried again.
#[tokio::test(flavor = "multi_thread")]
async fn a_closed_door_is_told_from_a_lost_line() {
    let (_t, _, there) = folders();
    for (door, kind) in [(Door::Refused, ErrorKind::Unsupported), (Door::Shut, ErrorKind::Unsupported), (Door::LineLost, ErrorKind::Network)] {
        let opts = SftpOptions { door, ..Default::default() };
        let keys = Arc::new(Keys::default());
        keys.ssh.lock().unwrap().push(opts.host_key.public_key().to_openssh().unwrap());
        let s = sftp(&there, 0, opts).await;
        let cfg = SftpConfig { host: "127.0.0.1".into(), port: s.port, user: USER.into(), auth: SshAuth::Password(PASSWORD.into()), max_parallel: 4 };
        let e = SftpRemote::connect(cfg, keys).await.err().unwrap();
        assert_eq!(e.kind, kind, "{e:?}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn ssh_keys_and_wrong_passwords() {
    let (t, _, there) = folders();
    let user = new_key();
    let opts = SftpOptions { user_key: Some(user.public_key().clone()), ..Default::default() };
    let host = opts.host_key.public_key().to_openssh().unwrap();
    let s = sftp(&there, 0, opts).await;
    let keys = Arc::new(Keys::default());
    keys.ssh.lock().unwrap().push(host);
    let file = t.path().join("id_test");
    std::fs::write(&file, user.to_openssh(russh::keys::ssh_key::LineEnding::LF).unwrap().as_bytes()).unwrap();
    let cfg = |auth| SftpConfig { host: "127.0.0.1".into(), port: s.port, user: USER.into(), auth, max_parallel: 4 };
    let path = from_native(&file).unwrap();
    SftpRemote::connect(cfg(SshAuth::Key { path: path.clone(), passphrase: None }), keys.clone()).await.unwrap();
    let e = SftpRemote::connect(cfg(SshAuth::Password("wrong".into())), keys.clone()).await.err().unwrap();
    assert_eq!(e.kind, ErrorKind::AuthFailed);

    let locked = user.encrypt(&mut russh::keys::key::safe_rng(), "open sesame").unwrap();
    std::fs::write(&file, locked.to_openssh(russh::keys::ssh_key::LineEnding::LF).unwrap().as_bytes()).unwrap();
    for wrong in [None, Some("nope".to_string())] {
        let e = SftpRemote::connect(cfg(SshAuth::Key { path: path.clone(), passphrase: wrong }), keys.clone()).await.err().unwrap();
        assert_eq!(e.kind, ErrorKind::NeedPassword, "{e:?}");
    }
    SftpRemote::connect(cfg(SshAuth::Key { path, passphrase: Some("open sesame".into()) }), keys).await.unwrap();
}

#[tokio::test(flavor = "multi_thread")]
async fn s3_details_links_and_storage_class() {
    let r = s3_rig("cargo").await;
    std::fs::write(r.here.join("p.txt"), b"hello").unwrap();
    simple(&LocalRemote, &*r.remote, &mut job(&r.local("p.txt"), "/p q.txt", ConflictRule::Ask)).await.unwrap();
    let s3 = r.remote.as_s3().unwrap();
    let mut info = s3.info("/p q.txt").await.unwrap();
    assert_eq!((info.size, info.content_type.as_deref()), (5, Some("text/plain")));
    info.user.insert("ship".into(), "ferry".into());
    info.content_type = Some("text/markdown".into());
    s3.update_info("/p q.txt", &info).await.unwrap();
    let now = s3.info("/p q.txt").await.unwrap();
    assert_eq!(now.user.get("ship").map(String::as_str), Some("ferry"));
    let link = s3.presign("/p q.txt", std::time::Duration::from_secs(60)).await.unwrap();
    assert_eq!(reqwest::get(&link).await.unwrap().text().await.unwrap(), "hello");
}
