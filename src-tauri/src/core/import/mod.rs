// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Read saved sites from other programs. Only runs when the user asks, and
//! passwords are counted, never taken along without a separate yes.

pub mod filezilla;
pub mod sshconfig;
pub mod winscp;

use super::sites::SiteConfig;
use serde::Serialize;

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Found {
    pub name: String,
    pub config: SiteConfig,
    pub has_password: bool,
    /// Something the user should know, such as a feature that is not carried over.
    pub note: Option<String>,
    #[serde(skip)]
    pub password: Option<String>,
}

impl Found {
    pub fn new(name: String, config: SiteConfig) -> Self {
        Self { name, config, has_password: false, note: None, password: None }
    }
}
