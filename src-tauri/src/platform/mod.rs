// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Everything that is specific to one operating system sits behind these
//! functions.

#[cfg(windows)]
mod drag;
#[cfg(not(windows))]
mod other;
#[cfg(windows)]
mod snap;
#[cfg(windows)]
mod windows_impl;

#[cfg(windows)]
pub use drag::{Lister, OutFile, Prepared, Reader, drag_local, drag_virtual};
#[cfg(not(windows))]
pub use other::{edit_file, open_url, recycle, reveal};
#[cfg(windows)]
pub use snap::{install as install_snap, set_rect as set_snap_rect};
#[cfg(windows)]
pub use windows_impl::{edit_file, is_windows_11, open_url, recycle, reveal};

/// What the system is called in messages.
pub const SYSTEM: &str = if cfg!(windows) {
    "Windows"
} else if cfg!(target_os = "macos") {
    "macOS"
} else {
    "The system"
};

/// Where passwords are kept.
pub const VAULT: &str = if cfg!(windows) {
    "Windows Credential Manager"
} else if cfg!(target_os = "macos") {
    "The macOS Keychain"
} else {
    "The system's keyring"
};

/// `README` and `readme` are the same file on a usual disk of this system.
pub const FOLDS_CASE: bool = cfg!(any(windows, target_os = "macos"));

/// File types that are shown, not run, when opened with their usual program.
const DOCUMENTS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "psd", "ai", "pdf", "docx", "xlsx", "pptx", "odt", "ods", "mp3", "wav", "mp4", "mov",
];

fn is_document(p: &std::path::Path) -> bool {
    p.extension().is_some_and(|e| DOCUMENTS.contains(&e.to_string_lossy().to_lowercase().as_str()))
}
