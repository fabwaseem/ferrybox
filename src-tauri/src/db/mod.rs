// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use crate::error::{AppError, Result};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Serialize, de::DeserializeOwned};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

#[derive(Clone)]
pub struct Db(Arc<Mutex<Connection>>);

/// Each entry runs once, in order. Never edit one that has shipped.
const MIGRATIONS: &[&str] = &[r"
CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL) STRICT;
CREATE TABLE sites (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  config TEXT NOT NULL,
  has_secret INTEGER NOT NULL DEFAULT 0,
  created INTEGER NOT NULL,
  last_used INTEGER
) STRICT;
CREATE TABLE host_keys (
  host TEXT NOT NULL, port INTEGER NOT NULL, key TEXT NOT NULL, fingerprint TEXT NOT NULL, added INTEGER NOT NULL,
  PRIMARY KEY (host, port, fingerprint)
) STRICT;
CREATE TABLE certs (
  host TEXT NOT NULL, port INTEGER NOT NULL, fingerprint TEXT NOT NULL, added INTEGER NOT NULL,
  PRIMARY KEY (host, port)
) STRICT;
CREATE TABLE jobs (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  batch TEXT NOT NULL,
  kind TEXT NOT NULL,
  src_site INTEGER NOT NULL,
  dst_site INTEGER NOT NULL,
  src_path TEXT NOT NULL,
  dst_path TEXT NOT NULL,
  name TEXT NOT NULL,
  size INTEGER NOT NULL DEFAULT 0,
  done INTEGER NOT NULL DEFAULT 0,
  state TEXT NOT NULL,
  prio INTEGER NOT NULL DEFAULT 0,
  detail TEXT NOT NULL,
  message TEXT,
  attempts INTEGER NOT NULL DEFAULT 0,
  not_before INTEGER NOT NULL DEFAULT 0,
  created INTEGER NOT NULL,
  finished INTEGER
) STRICT;
CREATE INDEX jobs_state ON jobs (state, prio, id);
CREATE INDEX jobs_batch ON jobs (batch, state);
", r"
CREATE TABLE trips (
  id TEXT PRIMARY KEY,
  site INTEGER NOT NULL,
  kind TEXT NOT NULL,
  route INTEGER,
  leg TEXT,
  undoes TEXT,
  created INTEGER NOT NULL,
  expires INTEGER NOT NULL,
  stage TEXT,
  note TEXT,
  web TEXT,
  look_before TEXT,
  look_after TEXT,
  finished INTEGER
) STRICT;
CREATE INDEX trips_stage ON trips (stage);
CREATE INDEX trips_created ON trips (created);
CREATE INDEX trips_undoes ON trips (undoes);
CREATE TABLE changes (
  owner TEXT NOT NULL UNIQUE,
  trip TEXT NOT NULL,
  path TEXT NOT NULL,
  what TEXT NOT NULL,
  state TEXT NOT NULL,
  before TEXT,
  mode INTEGER,
  file TEXT,
  bytes INTEGER NOT NULL DEFAULT 0,
  why TEXT,
  after TEXT,
  sha TEXT,
  at INTEGER NOT NULL
) STRICT;
CREATE INDEX changes_trip ON changes (trip, state);
CREATE TABLE routes (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  name TEXT NOT NULL,
  left_site INTEGER NOT NULL,
  left_path TEXT NOT NULL,
  right_site INTEGER NOT NULL,
  right_path TEXT NOT NULL,
  options TEXT NOT NULL,
  web TEXT,
  last_run INTEGER
) STRICT;
CREATE TABLE route_files (
  route INTEGER NOT NULL, path TEXT NOT NULL, l TEXT, r TEXT,
  PRIMARY KEY (route, path)
) STRICT, WITHOUT ROWID;
"];

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

impl Db {
    pub fn open(path: &Path) -> Result<Self> {
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::prepare(conn)
    }
    #[cfg(test)]
    pub fn memory() -> Self {
        Self::prepare(Connection::open_in_memory().unwrap()).unwrap()
    }

    fn prepare(mut conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        let version: usize = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > MIGRATIONS.len() {
            return Err(AppError::invalid("This data was saved by a newer version of Ferrybox.").hint("Install the latest version to open it."));
        }
        for (i, sql) in MIGRATIONS.iter().enumerate().skip(version) {
            let tx = conn.transaction()?;
            tx.execute_batch(sql)?;
            tx.pragma_update(None, "user_version", i + 1)?;
            tx.commit()?;
        }
        Ok(Self(Arc::new(Mutex::new(conn))))
    }

    pub fn with<T>(&self, f: impl FnOnce(&mut Connection) -> Result<T>) -> Result<T> {
        f(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub fn get_setting<T: DeserializeOwned>(&self, key: &str) -> Result<Option<T>> {
        let raw: Option<String> =
            self.with(|c| Ok(c.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional()?))?;
        // A value from another version that no longer fits falls back to the default.
        Ok(raw.and_then(|r| serde_json::from_str(&r).ok()))
    }

    pub fn set_setting<T: Serialize>(&self, key: &str, value: &T) -> Result<()> {
        let raw = serde_json::to_string(value)?;
        self.with(|c| {
            c.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
                params![key, raw],
            )?;
            Ok(())
        })
    }

    pub fn backup_to(&self, path: &Path) -> Result<()> {
        self.with(|c| {
            c.execute("VACUUM INTO ?1", [path.to_string_lossy()])?;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Version 1.0.0 as it was first built had only the first migration.
    #[test]
    fn data_of_the_first_version_is_kept() {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch(MIGRATIONS[0]).unwrap();
        c.pragma_update(None, "user_version", 1).unwrap();
        c.execute_batch(
            "INSERT INTO sites (name, config, created) VALUES ('Bakery', '{}', 1);
             INSERT INTO settings VALUES ('theme', '\"dark\"');
             INSERT INTO jobs (batch, kind, src_site, dst_site, src_path, dst_path, name, state, detail, created)
             VALUES ('b', 'copy', 0, 1, 'a', 'b', 'a', 'paused', '{}', 1);",
        )
        .unwrap();
        let db = Db::prepare(c).unwrap();
        assert_eq!(db.get_setting::<String>("theme").unwrap().unwrap(), "dark");
        let n = |t: &str| db.with(|c| Ok(c.query_row(&format!("SELECT count(*) FROM {t}"), [], |r| r.get::<_, i64>(0))?)).unwrap();
        assert_eq!([n("sites"), n("jobs"), n("trips"), n("routes")], [1, 1, 0, 0]);
    }

    #[test]
    fn data_of_a_later_version_is_not_touched() {
        let c = Connection::open_in_memory().unwrap();
        c.pragma_update(None, "user_version", MIGRATIONS.len() + 1).unwrap();
        assert!(Db::prepare(c).err().unwrap().message.contains("newer version"));
    }
}
