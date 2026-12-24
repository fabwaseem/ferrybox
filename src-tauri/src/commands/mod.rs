// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! What the window may ask for. Each command checks its arguments, then hands
//! over to `core`. They are all `async` so none runs on the window's thread.

pub mod app;
#[cfg(windows)]
pub mod drag;
pub mod files;
pub mod logbook;
pub mod preview;
pub mod sites;
pub mod sync;
pub mod transfer;

use crate::core::remote::path;
use crate::core::sites::LOCAL;
use crate::error::Result;
use crate::state::AppState;

pub type App<'a> = tauri::State<'a, AppState>;

pub fn clean(site: i64, p: &str) -> Result<String> {
    path::normalize(p, site == LOCAL)
}

pub fn clean_all(site: i64, ps: &[String]) -> Result<Vec<String>> {
    ps.iter().map(|p| clean(site, p)).collect()
}

pub fn check_name(site: i64, name: &str) -> Result<()> {
    if site == LOCAL { path::check_local_name(name) } else { path::check_name(name) }
}

/// For questions that change nothing: a connection that went stale is replaced
/// and the question asked once more.
macro_rules! ask {
    ($state:expr, $site:expr, |$r:ident| $body:expr) => {{
        let $r = $state.hub.get($site).await?;
        match async { $body }.await {
            Err(e) if crate::error::AppError::is_connection(&e) && $site != crate::core::sites::LOCAL => {
                $state.hub.drop_site($site);
                let $r = $state.hub.get($site).await?;
                async { $body }.await
            }
            r => r,
        }
    }};
}
pub(crate) use ask;
