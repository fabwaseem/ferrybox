// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! The same checks against servers other people wrote: OpenSSH, rclone and
//! SeaweedFS. They need the programs listed in the README under `tools/`:
//!
//!     cargo test --test transfers external -- --ignored

use super::*;
use std::process::{Child, Command, Stdio};

/// A server program that ends with the test.
pub struct Kid(Child);
impl Drop for Kid {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn tool(name: &str) -> PathBuf {
    fn find(d: &Path, name: &str) -> Option<PathBuf> {
        for e in std::fs::read_dir(d).ok()?.flatten() {
            let p = e.path();
            if p.is_dir() {
                if let Some(x) = find(&p, name) {
                    return Some(x);
                }
            } else if e.file_name() == name {
                return Some(p);
            }
        }
        None
    }
    find(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools"), name).unwrap_or_else(|| panic!("{name} is not in tools/, see the README"))
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
}

async fn start(cmd: &mut Command, port: u16, log: &Path) -> Kid {
    let out = std::fs::File::create(log).unwrap();
    let mut kid = Kid(cmd.stdin(Stdio::null()).stdout(out.try_clone().unwrap()).stderr(out).spawn().unwrap());
    for _ in 0..200 {
        if tokio::net::TcpStream::connect(("127.0.0.1", port)).await.is_ok() {
            return kid;
        }
        if kid.0.try_wait().unwrap().is_some() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    panic!("the server did not start:\n{}", std::fs::read_to_string(log).unwrap_or_default());
}

type Connect = Box<dyn Fn() -> futures::future::BoxFuture<'static, Arc<dyn Remote>> + Send + Sync>;

async fn rig(tmp: tempfile::TempDir, here: PathBuf, there: PathBuf, base: String, breaker: Breaker, kid: Kid, connect: Connect) -> Rig {
    let remote = connect().await;
    Rig { _tmp: tmp, here, there, base, remote, breaker: Some(breaker), _server: None, _kid: Some(kid), connect }
}

fn sftp_connect(port: u16, user: String, auth: SshAuth) -> Connect {
    let keys = Arc::new(Keys::default());
    Box::new(move || {
        let cfg = SftpConfig { host: "127.0.0.1".into(), port, user: user.clone(), auth: auth.clone(), max_parallel: 4 };
        let keys = keys.clone();
        Box::pin(async move {
            // A server that has only just started may still turn people away.
            for _ in 0..20 {
                match SftpRemote::connect(cfg.clone(), keys.clone()).await {
                    Ok(r) => return Arc::new(r) as Arc<dyn Remote>,
                    Err(e) if e.kind == ErrorKind::HostKeyUnknown => {
                        let k = keys.seen.lock().unwrap().take().unwrap();
                        keys.ssh.lock().unwrap().push(k.0);
                    }
                    Err(e) if e.is_connection() => tokio::time::sleep(std::time::Duration::from_millis(250)).await,
                    Err(e) => panic!("{e:?}"),
                }
            }
            panic!("the server never let the test in")
        })
    })
}

/// OpenSSH's own server, signed in with a key made for this test only.
async fn openssh() -> Rig {
    let (tmp, here, there) = folders();
    let t = tmp.path().to_path_buf();
    let keygen = tool("ssh-keygen.exe");
    for k in ["host", "me"] {
        let ok = Command::new(&keygen).args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(t.join(k)).status().unwrap();
        assert!(ok.success());
    }
    std::fs::copy(t.join("me.pub"), t.join("allowed")).unwrap();
    let port = free_port();
    let s = |p: PathBuf| p.to_string_lossy().replace('\\', "/");
    std::fs::write(
        t.join("sshd_config"),
        format!(
            "Port {port}\nListenAddress 127.0.0.1\nHostKey \"{}\"\nAuthorizedKeysFile \"{}\"\nStrictModes no\nPasswordAuthentication no\nPubkeyAuthentication yes\nPidFile \"{}\"\nSubsystem sftp \"{}\"\n",
            s(t.join("host")),
            s(t.join("allowed")),
            s(t.join("sshd.pid")),
            s(tool("sftp-server.exe")),
        ),
    )
    .unwrap();
    let kid = start(Command::new(tool("sshd.exe")).args(["-D", "-e", "-f"]).arg(t.join("sshd_config")), port, &t.join("sshd.log")).await;
    let breaker = Breaker::new(port).await;
    let base = format!("/{}", s(there.canonicalize().unwrap()).trim_start_matches("//?/"));
    let auth = SshAuth::Key { path: t.join("me").to_string_lossy().into_owned(), passphrase: None };
    let connect = sftp_connect(breaker.port, std::env::var("USERNAME").unwrap(), auth);
    rig(tmp, here, there, base, breaker, kid, connect).await
}

async fn rclone(kind: &str) -> Rig {
    let (tmp, here, there) = folders();
    std::fs::create_dir_all(there.join("cargo")).unwrap();
    let port = free_port();
    let mut c = Command::new(tool("rclone.exe"));
    c.args(["serve", kind]).arg(&there).args(["--addr", &format!("127.0.0.1:{port}"), "--config", "NUL", "--vfs-cache-mode", "off", "--dir-cache-time", "0s"]);
    if kind == "s3" {
        c.arg("--auth-key").arg(format!("{ACCESS_KEY},{SECRET_KEY}"));
    } else {
        c.args(["--user", USER, "--pass", PASSWORD]);
    }
    if matches!(kind, "sftp" | "webdav") {
        // Both rename and seek, which a plain stream cannot.
        c.args(["--vfs-cache-mode", "writes", "--vfs-write-back", "0s"]).arg("--cache-dir").arg(tmp.path().join("cache"));
    }
    if kind == "ftp" {
        c.args(["--vfs-cache-mode", "writes", "--vfs-write-back", "0s"]).arg("--cache-dir").arg(tmp.path().join("cache"));
    }
    let kid = start(&mut c, port, &tmp.path().join("rclone.log")).await;
    let breaker = Breaker::new(port).await;
    let through = breaker.port;
    let (mut base, mut root) = (String::new(), there);
    let connect: Connect = match kind {
        "sftp" => sftp_connect(through, USER.into(), SshAuth::Password(PASSWORD.into())),
        "ftp" => Box::new(move || {
            Box::pin(async move {
                let cfg = FtpConfig { host: "127.0.0.1".into(), port: through, user: USER.into(), password: PASSWORD.into(), security: FtpSecurity::None, max_parallel: 3 };
                Arc::new(FtpRemote::connect(cfg, Arc::new(Keys::default())).await.unwrap()) as Arc<dyn Remote>
            })
        }),
        "webdav" => Box::new(move || {
            Box::pin(async move {
                let cfg = DavConfig { url: format!("http://127.0.0.1:{through}"), user: USER.into(), password: PASSWORD.into(), max_parallel: 4 };
                Arc::new(DavRemote::connect(cfg).await.unwrap()) as Arc<dyn Remote>
            })
        }),
        _ => {
            root = root.join("cargo");
            base = String::new();
            s3_connect(through)
        }
    };
    rig(tmp, here, root, base, breaker, kid, connect).await
}

fn s3_connect(port: u16) -> Connect {
    Box::new(move || {
        Box::pin(async move {
            let cfg = S3Config {
                endpoint: format!("http://127.0.0.1:{port}"),
                region: "us-east-1".into(),
                bucket: "cargo".into(),
                access_key: ACCESS_KEY.into(),
                secret_key: SECRET_KEY.into(),
                path_style: true,
                max_parallel: 4,
            };
            Arc::new(S3Remote::connect(cfg).await.unwrap()) as Arc<dyn Remote>
        })
    })
}

macro_rules! external {
    ($($name:ident: $rig:expr => $check:ident($($arg:expr),*);)*) => {$(
        #[tokio::test(flavor = "multi_thread")]
        #[ignore = "needs the server programs in tools/"]
        async fn $name() {
            let r = $rig.await;
            $check(&r $(, $arg)*).await;
        }
    )*};
}

external! {
    openssh_basics: openssh() => basics();
    openssh_resume: openssh() => pause_and_resume(40_000_001, true);
    openssh_lost_lines: openssh() => cut_lines(20_000_003);
    rclone_sftp_basics: rclone("sftp") => basics();
    rclone_sftp_resume: rclone("sftp") => pause_and_resume(20_000_001, true);
    rclone_ftp_basics: rclone("ftp") => basics();
    // It does not announce REST, so starting over is the only safe choice.
    rclone_ftp_starts_over: rclone("ftp") => pause_and_resume(20_000_001, false);
    rclone_webdav_basics: rclone("webdav") => basics();
    rclone_webdav_lost_lines: rclone("webdav") => cut_lines(8_000_003);
    rclone_s3_basics: rclone("s3") => basics();
    rclone_s3_resume: rclone("s3") => pause_and_resume(45_000_001, true);
}

/// SeaweedFS keeps objects in its own format, so everything is read back through S3.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs the server programs in tools/"]
async fn seaweedfs_multipart_metadata_and_links() {
    let (tmp, here, _) = folders();
    // It also uses this number + 10000, so a random one can be too high.
    let port = 14375;
    let conf = tmp.path().join("s3.json");
    std::fs::write(
        &conf,
        serde_json::json!({"identities": [{"name": "t", "credentials": [{"accessKey": ACCESS_KEY, "secretKey": SECRET_KEY}], "actions": ["Admin", "Read", "Write", "List", "Tagging"]}]}).to_string(),
    )
    .unwrap();
    let data_dir = tmp.path().join("weed");
    std::fs::create_dir_all(&data_dir).unwrap();
    let p = |n: u16| n.to_string();
    let mut c = Command::new(tool("weed.exe"));
    c.current_dir(tmp.path()).args(["server", "-s3", "-ip=127.0.0.1", "-ip.bind=127.0.0.1", "-volume.max=20", "-master.volumeSizeLimitMB=64"]);
    c.arg(format!("-dir={}", data_dir.display())).arg(format!("-s3.port={}", p(port))).arg(format!("-s3.config={}", conf.display()));
    // Its internal ports use the number + 10000 too, so keep them low and apart.
    c.args(["-master.port=14371", "-volume.port=14372", "-filer.port=14373"]);
    let _kid = start(&mut c, port, &tmp.path().join("weed.log")).await;

    let breaker = Breaker::new(port).await;
    let open = s3_connect(breaker.port);
    // The bucket has to exist first; the server may need a moment after it listens.
    let mut made;
    let mut waits = 0;
    loop {
        made = Command::new(tool("rclone.exe"))
        .args(["mkdir", ":s3:cargo", "--config", "NUL", "--s3-provider", "Other", "--s3-access-key-id", ACCESS_KEY, "--s3-secret-access-key", SECRET_KEY, "--s3-endpoint"])
        .arg(format!("http://127.0.0.1:{port}"))
        .output()
        .unwrap();
        waits += 1;
        if made.status.success() || waits > 10 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    assert!(made.status.success(), "{}", String::from_utf8_lossy(&made.stderr));

    let data = noise(45_000_001, 11);
    std::fs::write(here.join("big.bin"), &data).unwrap();
    let local = |n: &str| from_native(&here.join(n)).unwrap();
    let r = open().await;
    let stop = CancellationToken::new();
    let saver = Saver { stop_at: Some((25_000_000, stop.clone())), ..Default::default() };
    let mut up = job(&local("big.bin"), "/a b/big.bin", ConflictRule::Ask);
    assert!(matches!(go(&LocalRemote, &*r, &mut up, &saver, &stop).await.unwrap(), Outcome::Stopped));
    assert!(r.stat("/a b/big.bin").await.unwrap().is_none(), "nothing may appear before it is complete");
    let mut later = saver.last.lock().unwrap().clone().unwrap();
    assert!(later.checkpoint.offset > 0);
    let r = open().await;
    // Finish over a line that drops once.
    breaker.cut_after(8_000_000);
    let mut tries = 0;
    while !matches!(simple(&LocalRemote, &*r, &mut later).await, Ok(Outcome::Done { .. })) {
        tries += 1;
        assert!(tries < 5);
    }
    assert!(breaker.cuts() > 0);
    simple(&*r, &LocalRemote, &mut job("/a b/big.bin", &local("back.bin"), ConflictRule::Ask)).await.unwrap();
    assert!(std::fs::read(here.join("back.bin")).unwrap() == data);

    let s3 = r.as_s3().unwrap();
    std::fs::write(here.join("p.txt"), b"hello").unwrap();
    simple(&LocalRemote, &*r, &mut job(&local("p.txt"), "/p q.txt", ConflictRule::Ask)).await.unwrap();
    let mut info = s3.info("/p q.txt").await.unwrap();
    info.user.insert("ship".into(), "ferry".into());
    s3.update_info("/p q.txt", &info).await.unwrap();
    assert_eq!(s3.info("/p q.txt").await.unwrap().user.get("ship").map(String::as_str), Some("ferry"));
    let link = s3.presign("/p q.txt", std::time::Duration::from_secs(60)).await.unwrap();
    assert_eq!(reqwest::get(&link).await.unwrap().text().await.unwrap(), "hello");
}
