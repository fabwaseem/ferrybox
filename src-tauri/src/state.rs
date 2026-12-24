// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use crate::core::edit::Editor;
use crate::core::logbook::{Logbook, Routes, Rules, UndoRow};
use crate::core::import::Found;
use crate::core::queue::Queue;
use crate::core::sites::Hub;
use crate::core::remote::Fingerprint;
use crate::core::sync::SyncRow;
use crate::db::Db;
use crate::error::Result;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use tokio_util::sync::CancellationToken;

/// A comparison the user is looking at. Applying it uses these rows, not
/// something the window sends back.
#[derive(Clone)]
pub struct SavedPlan {
    pub left: (i64, String),
    pub right: (i64, String),
    pub rows: Vec<SyncRow>,
    /// The saved route it belongs to.
    pub route: Option<i64>,
    pub equal: Vec<(String, Fingerprint, Fingerprint)>,
    pub names: Vec<(String, String)>,
    pub exclude: Vec<String>,
    pub made: std::time::Instant,
}

#[derive(Clone)]
pub struct Preview {
    pub site: i64,
    pub path: String,
    pub size: u64,
    pub mime: String,
}

pub struct AppState {
    pub db: Db,
    pub hub: Arc<Hub>,
    pub queue: Arc<Queue>,
    pub editor: Arc<Editor>,
    pub logbook: Arc<Logbook>,
    pub routes: Routes,
    pub data_dir: PathBuf,
    pub ops: Mutex<HashMap<String, CancellationToken>>,
    pub plans: Mutex<HashMap<String, SavedPlan>>,
    /// The trip whose undo is on screen.
    pub undo: Mutex<Option<(String, Vec<UndoRow>)>>,
    pub previews: Mutex<HashMap<String, Preview>>,
    pub imports: Mutex<Vec<Found>>,
    /// Stops the event stream of a window that was reloaded.
    pub stream: Mutex<CancellationToken>,
    /// The window has been asked whether to close while transfers run.
    pub asked_to_close: AtomicBool,
}

pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Lets the window cancel a long operation by the id it chose.
pub struct Op<'a> {
    state: &'a AppState,
    id: String,
    pub stop: CancellationToken,
}
impl AppState {
    /// Whatever was kept keeps its date.
    pub fn tune(&self, s: &Settings) {
        s.apply(&self.queue);
        self.logbook.configure(s.rules());
    }
    pub fn op(&self, id: &str) -> Op<'_> {
        let stop = CancellationToken::new();
        lock(&self.ops).insert(id.into(), stop.clone());
        Op { state: self, id: id.into(), stop }
    }
}
impl Drop for Op<'_> {
    fn drop(&mut self) {
        lock(&self.state.ops).remove(&self.id);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    /// `system`, `light` or `dark`
    pub theme: String,
    pub parallel: usize,
    /// KB per second, 0 for no limit.
    pub speed_limit: u64,
    pub keep_times: bool,
    pub verify_content: bool,
    pub max_attempts: u32,
    pub default_rule: crate::core::engine::ConflictRule,
    pub show_hidden: bool,
    pub confirm_delete: bool,
    pub auto_resume: bool,
    /// Full path of the editor program; empty means the usual one.
    pub editor: String,
    pub welcomed: bool,
    /// Keep a copy of what is replaced or deleted.
    pub keep_old: bool,
    /// How long.
    pub keep_days: i64,
    /// MB; larger files are not kept.
    pub keep_largest: u64,
    /// Who delivers, on receipts.
    pub business: String,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            theme: "system".into(),
            parallel: 4,
            speed_limit: 0,
            keep_times: true,
            verify_content: false,
            max_attempts: 10,
            default_rule: Default::default(),
            show_hidden: false,
            confirm_delete: true,
            auto_resume: false,
            editor: String::new(),
            welcomed: false,
            keep_old: true,
            keep_days: 30,
            keep_largest: 50,
            business: String::new(),
        }
    }
}

impl Settings {
    pub fn load(db: &Db) -> Result<Self> {
        Ok(db.get_setting("settings")?.unwrap_or_default())
    }
    pub fn tidy(mut self) -> Self {
        self.parallel = self.parallel.clamp(1, 10);
        self.max_attempts = self.max_attempts.clamp(1, 20);
        self.keep_days = self.keep_days.clamp(1, 365);
        self.keep_largest = self.keep_largest.clamp(1, 2000);
        self.speed_limit = self.speed_limit.min(10_000_000);
        if !matches!(self.theme.as_str(), "light" | "dark") {
            self.theme = "system".into();
        }
        self
    }
    pub fn rules(&self) -> Rules {
        Rules { keep: self.keep_old, days: self.keep_days, largest: self.keep_largest * 1024 * 1024 }
    }
    pub fn apply(&self, queue: &Queue) {
        queue.limiter.set(self.speed_limit * 1024);
        queue.configure(crate::core::queue::QueueSettings {
            parallel: self.parallel,
            keep_times: self.keep_times,
            verify_content: self.verify_content,
            max_attempts: self.max_attempts,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_from_the_paid_version_opens_and_its_licence_is_ignored() {
        let db = Db::memory();
        db.set_setting("license", &"FERRY-old-key").unwrap();
        db.set_setting("trial_started", &1_766_000_000_000_i64).unwrap();
        db.set_setting("settings", &serde_json::json!({ "theme": "dark", "keepDays": 365, "license": "x", "pro": true })).unwrap();
        let s = Settings::load(&db).unwrap().tidy();
        assert_eq!((s.theme.as_str(), s.keep_days), ("dark", 365));
        assert_eq!(s.rules().days, 365);
    }
}
