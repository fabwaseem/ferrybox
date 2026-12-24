// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Saved sites, their secrets, and one live connection per site.

use super::remote::ftp::{FtpConfig, FtpRemote, FtpSecurity};
use super::remote::local::LocalRemote;
use super::remote::s3::{S3Config, S3Remote};
use super::remote::sftp::{HostKeys, SftpConfig, SftpRemote, SshAuth};
use super::remote::tls::CertPins;
use super::remote::webdav::{DavConfig, DavRemote};
use super::remote::{Remote, path};
use crate::db::{Db, now_ms};
use crate::error::{AppError, ErrorKind, Result};
use async_trait::async_trait;
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

pub const LOCAL: i64 = 0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Protocol {
    Sftp,
    Ftp,
    S3,
    Webdav,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AuthKind {
    #[default]
    Password,
    Key,
    Agent,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SiteConfig {
    pub protocol: Protocol,
    /// Host name; for WebDAV the full URL; for S3 the endpoint.
    pub host: String,
    pub port: u16,
    pub user: String,
    pub auth: AuthKind,
    pub key_path: String,
    pub security: FtpSecurity,
    pub preset: String,
    pub region: String,
    pub bucket: String,
    pub path_style: bool,
    pub remote_dir: String,
    pub local_dir: String,
    pub max_parallel: usize,
    /// Marks sites that deserve extra care, such as production servers.
    pub tint: String,
    pub sample: bool,
}

impl Default for SiteConfig {
    fn default() -> Self {
        Self {
            protocol: Protocol::Sftp,
            host: String::new(),
            port: 22,
            user: String::new(),
            auth: AuthKind::Password,
            key_path: String::new(),
            security: FtpSecurity::Explicit,
            preset: String::new(),
            region: String::new(),
            bucket: String::new(),
            path_style: false,
            remote_dir: String::new(),
            local_dir: String::new(),
            max_parallel: 4,
            tint: String::new(),
            sample: false,
        }
    }
}

impl SiteConfig {
    pub fn is_cloud(&self) -> bool {
        matches!(self.protocol, Protocol::S3 | Protocol::Webdav)
    }

    pub fn check(&mut self) -> Result<()> {
        for s in [&mut self.host, &mut self.user, &mut self.region, &mut self.bucket, &mut self.remote_dir, &mut self.local_dir] {
            *s = s.trim().to_string();
            if s.chars().any(char::is_control) {
                return Err(AppError::invalid("One of the fields contains a hidden character.").hint("Type it again instead of pasting it."));
            }
        }
        self.max_parallel = self.max_parallel.clamp(1, 10);
        match self.protocol {
            Protocol::Sftp | Protocol::Ftp => {
                if self.host.is_empty() || self.host.contains(['/', '\\', ' ', '@']) {
                    return Err(AppError::invalid("Enter a server address, such as files.example.com."));
                }
                if self.port == 0 {
                    return Err(AppError::invalid("Enter a port between 1 and 65535."));
                }
                if self.user.is_empty() {
                    return Err(AppError::invalid("Enter a user name."));
                }
                if self.protocol == Protocol::Sftp && self.auth == AuthKind::Key && self.key_path.trim().is_empty() {
                    return Err(AppError::invalid("Choose a key file."));
                }
            }
            Protocol::Webdav | Protocol::S3 => {
                let need = self.protocol == Protocol::Webdav || self.preset != "aws";
                if need && !(self.host.starts_with("https://") || self.host.starts_with("http://")) {
                    return Err(AppError::invalid("Enter an address that starts with https://."));
                }
                if self.protocol == Protocol::S3 && self.user.is_empty() {
                    return Err(AppError::invalid("Enter an access key."));
                }
            }
        }
        if !self.remote_dir.is_empty() {
            self.remote_dir = path::normalize(&self.remote_dir, false)?;
        }
        if !self.local_dir.is_empty() {
            self.local_dir = path::normalize(&self.local_dir, true)?;
        }
        Ok(())
    }

    fn needs_secret(&self) -> bool {
        match self.protocol {
            Protocol::Sftp => self.auth == AuthKind::Password,
            Protocol::Ftp => !self.user.eq_ignore_ascii_case("anonymous"),
            Protocol::S3 => true,
            Protocol::Webdav => !self.user.is_empty(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    pub id: i64,
    pub name: String,
    pub has_secret: bool,
    pub last_used: Option<i64>,
    #[serde(flatten)]
    pub config: SiteConfig,
}

fn row(r: &Row<'_>) -> rusqlite::Result<Site> {
    let raw: String = r.get("config")?;
    Ok(Site {
        id: r.get("id")?,
        name: r.get("name")?,
        has_secret: r.get("has_secret")?,
        last_used: r.get("last_used")?,
        config: serde_json::from_str(&raw).unwrap_or_default(),
    })
}

pub trait Secrets: Send + Sync {
    fn get(&self, id: i64) -> Result<Option<String>>;
    fn set(&self, id: i64, secret: &str) -> Result<()>;
    fn delete(&self, id: i64) -> Result<()>;
}

/// Windows Credential Manager, the macOS Keychain, or the Secret Service of Linux.
pub struct Vault {
    pub service: String,
}

impl Vault {
    fn entry(&self, id: i64) -> Result<keyring::Entry> {
        keyring::Entry::new(&self.service, &format!("site-{id}")).map_err(vault_err)
    }
}

fn vault_err(e: keyring::Error) -> AppError {
    AppError::internal(format!("{} reported a problem: {e}", crate::platform::VAULT)).hint(if cfg!(any(windows, target_os = "macos")) {
        "Sign out of your computer and back in, then try again."
    } else {
        "Ferrybox needs a keyring such as GNOME Keyring or KWallet to save passwords. Without one, leave the password empty and type it each time."
    })
}

impl Secrets for Vault {
    fn get(&self, id: i64) -> Result<Option<String>> {
        match self.entry(id)?.get_password() {
            Ok(s) => Ok(Some(s)),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(vault_err(e)),
        }
    }
    fn set(&self, id: i64, secret: &str) -> Result<()> {
        self.entry(id)?.set_password(secret).map_err(vault_err)
    }
    fn delete(&self, id: i64) -> Result<()> {
        match self.entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(vault_err(e)),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrustedKey {
    pub kind: &'static str,
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
    pub added: i64,
}

/// Accepted SSH host keys and FTPS certificates.
pub struct Trust {
    db: Db,
    offered: Mutex<HashMap<(String, u16, String), String>>,
}

impl HostKeys for Trust {
    fn known(&self, host: &str, port: u16) -> Vec<String> {
        self.db
            .with(|c| {
                let mut q = c.prepare("SELECT key FROM host_keys WHERE host = ?1 AND port = ?2")?;
                let rows = q.query_map(params![host.to_lowercase(), port], |r| r.get(0))?;
                Ok(rows.collect::<rusqlite::Result<_>>()?)
            })
            .unwrap_or_default()
    }
    fn offered(&self, host: &str, port: u16, key: &str, fingerprint: &str) {
        let k = (host.to_lowercase(), port, fingerprint.to_string());
        self.offered.lock().unwrap_or_else(PoisonError::into_inner).insert(k, key.to_string());
    }
}

impl CertPins for Trust {
    fn pinned(&self, host: &str, port: u16) -> Option<String> {
        self.db
            .with(|c| {
                Ok(c.query_row("SELECT fingerprint FROM certs WHERE host = ?1 AND port = ?2", params![host.to_lowercase(), port], |r| {
                    r.get(0)
                })
                .optional()?)
            })
            .ok()
            .flatten()
    }
    fn offered(&self, host: &str, port: u16, fingerprint: &str) {
        HostKeys::offered(self, host, port, "", fingerprint);
    }
}

impl Trust {
    /// Accept exactly the key or certificate the server showed us a moment ago.
    pub fn accept(&self, host: &str, port: u16, fingerprint: &str) -> Result<()> {
        let k = (host.to_lowercase(), port, fingerprint.to_string());
        let key = self.offered.lock().unwrap_or_else(PoisonError::into_inner).remove(&k).ok_or_else(|| {
            AppError::invalid("The server has not shown this key.").hint("Connect again and compare the fingerprint.")
        })?;
        self.db.with(|c| {
            let tx = c.transaction()?;
            if key.is_empty() {
                tx.execute("INSERT OR REPLACE INTO certs VALUES (?1, ?2, ?3, ?4)", params![k.0, port, fingerprint, now_ms()])?;
            } else {
                // A changed key replaces the old one, or the old one would stay valid.
                tx.execute("DELETE FROM host_keys WHERE host = ?1 AND port = ?2", params![k.0, port])?;
                tx.execute("INSERT INTO host_keys VALUES (?1, ?2, ?3, ?4, ?5)", params![k.0, port, key, fingerprint, now_ms()])?;
            }
            tx.commit()?;
            Ok(())
        })
    }

    pub fn list(&self) -> Result<Vec<TrustedKey>> {
        self.db.with(|c| {
            let mut q = c.prepare(
                "SELECT 'ssh', host, port, fingerprint, added FROM host_keys UNION ALL SELECT 'tls', * FROM certs ORDER BY 2, 3",
            )?;
            let rows = q.query_map([], |r| {
                let kind: String = r.get(0)?;
                Ok(TrustedKey {
                    kind: if kind == "ssh" { "ssh" } else { "tls" },
                    host: r.get(1)?,
                    port: r.get(2)?,
                    fingerprint: r.get(3)?,
                    added: r.get(4)?,
                })
            })?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn forget(&self, host: &str, port: u16) -> Result<()> {
        self.db.with(|c| {
            c.execute("DELETE FROM host_keys WHERE host = ?1 AND port = ?2", params![host, port])?;
            c.execute("DELETE FROM certs WHERE host = ?1 AND port = ?2", params![host, port])?;
            Ok(())
        })
    }
}

/// What the queue needs from the outside. Tests plug in their own.
#[async_trait]
pub trait Connector: Send + Sync {
    async fn get(&self, site: i64) -> Result<Arc<dyn Remote>>;
    /// Forget a connection that stopped working.
    fn drop_site(&self, site: i64);
}

type Slot = Arc<tokio::sync::Mutex<Option<Arc<dyn Remote>>>>;

pub struct Hub {
    pub db: Db,
    pub trust: Arc<Trust>,
    secrets: Arc<dyn Secrets>,
    /// Typed in but not saved.
    session: Mutex<HashMap<i64, String>>,
    live: Mutex<HashMap<i64, Slot>>,
    local: Arc<dyn Remote>,
    /// Where the practice site keeps its files.
    sample_dir: Option<String>,
}

impl Hub {
    pub fn new(db: Db, secrets: Arc<dyn Secrets>) -> Self {
        let trust = Arc::new(Trust { db: db.clone(), offered: Mutex::default() });
        Self { db, trust, secrets, session: Mutex::default(), live: Mutex::default(), local: Arc::new(LocalRemote), sample_dir: None }
    }

    pub fn with_sample(mut self, dir: String) -> Self {
        self.sample_dir = Some(dir);
        self
    }

    pub fn sites(&self) -> Result<Vec<Site>> {
        self.db.with(|c| {
            let mut q = c.prepare("SELECT * FROM sites ORDER BY name COLLATE NOCASE, id")?;
            let rows = q.query_map([], row)?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        })
    }

    pub fn site(&self, id: i64) -> Result<Site> {
        self.db
            .with(|c| Ok(c.query_row("SELECT * FROM sites WHERE id = ?1", [id], row).optional()?))?
            .ok_or_else(|| AppError::new(ErrorKind::NotFound, "This site was deleted."))
    }

    /// `secret`: `None` keeps what is stored, an empty string removes it.
    pub fn save(&self, id: Option<i64>, name: &str, mut config: SiteConfig, secret: Option<String>) -> Result<Site> {
        config.check()?;
        let name = if name.trim().is_empty() { config.host.clone() } else { name.trim().to_string() };
        let raw = serde_json::to_string(&config)?;
        let id = self.db.with(|c| {
            Ok(match id {
                Some(id) => {
                    c.execute("UPDATE sites SET name = ?2, config = ?3 WHERE id = ?1", params![id, name, raw])?;
                    id
                }
                None => {
                    c.execute("INSERT INTO sites (name, config, created) VALUES (?1, ?2, ?3)", params![name, raw, now_ms()])?;
                    c.last_insert_rowid()
                }
            })
        })?;
        if let Some(s) = secret {
            self.store_secret(id, &s)?;
        }
        self.drop_site(id);
        self.site(id)
    }

    fn store_secret(&self, id: i64, secret: &str) -> Result<()> {
        if secret.is_empty() {
            self.secrets.delete(id)?;
        } else {
            self.secrets.set(id, secret)?;
        }
        self.session.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
        self.db.with(|c| {
            c.execute("UPDATE sites SET has_secret = ?2 WHERE id = ?1", params![id, !secret.is_empty()])?;
            Ok(())
        })
    }

    pub fn unlock(&self, id: i64, secret: String, remember: bool) -> Result<()> {
        if remember {
            self.store_secret(id, &secret)?;
        } else {
            self.session.lock().unwrap_or_else(PoisonError::into_inner).insert(id, secret);
        }
        self.drop_site(id);
        Ok(())
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.drop_site(id);
        self.secrets.delete(id)?;
        self.db.with(|c| {
            let tx = c.transaction()?;
            // A route to nowhere is of no use.
            tx.execute("DELETE FROM route_files WHERE route IN (SELECT id FROM routes WHERE ?1 IN (left_site, right_site))", [id])?;
            tx.execute("DELETE FROM routes WHERE ?1 IN (left_site, right_site)", [id])?;
            tx.execute("DELETE FROM sites WHERE id = ?1", [id])?;
            tx.commit()?;
            Ok(())
        })
    }

    pub fn is_connected(&self, id: i64) -> bool {
        let slot = self.live.lock().unwrap_or_else(PoisonError::into_inner).get(&id).cloned();
        slot.is_some_and(|s| s.try_lock().is_ok_and(|g| g.as_ref().is_some_and(|r| r.is_alive())))
    }

    fn secret(&self, site: &Site) -> Result<Option<String>> {
        if let Some(s) = self.session.lock().unwrap_or_else(PoisonError::into_inner).get(&site.id) {
            return Ok(Some(s.clone()));
        }
        if site.has_secret { self.secrets.get(site.id) } else { Ok(None) }
    }

    async fn dial(&self, site: &Site) -> Result<Arc<dyn Remote>> {
        let c = &site.config;
        if c.sample {
            let dir = self.sample_dir.clone().ok_or_else(|| AppError::unsupported("practice files"))?;
            return Ok(Arc::new(super::remote::sample::SampleRemote::new(dir)));
        }
        let secret = self.secret(site)?;
        if secret.is_none() && c.needs_secret() {
            let what = if c.protocol == Protocol::S3 { "secret" } else { "password" };
            return Err(AppError::new(ErrorKind::NeedPassword, format!("Enter the {what} for {}.", site.name))
                .data(serde_json::json!({ "what": what })));
        }
        let word = secret.clone().unwrap_or_default();
        Ok(match c.protocol {
            Protocol::Sftp => {
                let auth = match c.auth {
                    AuthKind::Password => SshAuth::Password(word),
                    AuthKind::Key => SshAuth::Key { path: path::normalize(&c.key_path, true)?, passphrase: secret },
                    AuthKind::Agent => SshAuth::Agent,
                };
                let cfg = SftpConfig { host: c.host.clone(), port: c.port, user: c.user.clone(), auth, max_parallel: c.max_parallel };
                Arc::new(SftpRemote::connect(cfg, self.trust.clone()).await?)
            }
            Protocol::Ftp => {
                let cfg = FtpConfig {
                    host: c.host.clone(),
                    port: c.port,
                    user: c.user.clone(),
                    password: if c.needs_secret() { word } else { "ferrybox@".into() },
                    security: c.security,
                    max_parallel: c.max_parallel,
                };
                Arc::new(FtpRemote::connect(cfg, self.trust.clone()).await?)
            }
            Protocol::S3 => {
                let cfg = S3Config {
                    endpoint: c.host.clone(),
                    region: c.region.clone(),
                    bucket: c.bucket.clone(),
                    access_key: c.user.clone(),
                    secret_key: word,
                    path_style: c.path_style,
                    max_parallel: c.max_parallel,
                };
                Arc::new(S3Remote::connect(cfg).await?)
            }
            Protocol::Webdav => {
                let cfg = DavConfig { url: c.host.clone(), user: c.user.clone(), password: word, max_parallel: c.max_parallel };
                Arc::new(DavRemote::connect(cfg).await?)
            }
        })
    }
}

#[async_trait]
impl Connector for Hub {
    async fn get(&self, id: i64) -> Result<Arc<dyn Remote>> {
        if id == LOCAL {
            return Ok(self.local.clone());
        }
        let slot = self.live.lock().unwrap_or_else(PoisonError::into_inner).entry(id).or_default().clone();
        // Holding this makes everyone else wait for the same connection attempt.
        let mut slot = slot.lock().await;
        if let Some(r) = slot.as_ref().filter(|r| r.is_alive()) {
            return Ok(r.clone());
        }
        let site = self.site(id)?;
        let remote = self.dial(&site).await?;
        *slot = Some(remote.clone());
        self.db.with(|c| {
            c.execute("UPDATE sites SET last_used = ?2 WHERE id = ?1", params![id, now_ms()])?;
            Ok(())
        })?;
        Ok(remote)
    }

    fn drop_site(&self, id: i64) {
        self.live.lock().unwrap_or_else(PoisonError::into_inner).remove(&id);
    }
}
