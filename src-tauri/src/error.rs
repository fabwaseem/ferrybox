// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! One error type for the whole app. Every variant reaches the user as a plain
//! sentence plus a next step.

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ErrorKind {
    NotFound,
    PermissionDenied,
    AlreadyExists,
    NeedPassword,
    AuthFailed,
    HostKeyUnknown,
    HostKeyChanged,
    CertUntrusted,
    Network,
    Timeout,
    Unsupported,
    SourceChanged,
    VerifyFailed,
    Conflict,
    Invalid,
    NoSpace,
    Cancelled,
    Internal,
}

#[derive(Debug, Clone, Serialize, thiserror::Error)]
#[error("{message}")]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub kind: ErrorKind,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// Structured facts for the UI, such as the two fingerprints of a changed key.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<serde_json::Value>,
}

pub type Result<T, E = AppError> = std::result::Result<T, E>;

impl AppError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), hint: None, data: None }
    }
    pub fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }
    pub fn data(mut self, data: serde_json::Value) -> Self {
        self.data = Some(data);
        self
    }
    /// Worth retrying without the user doing anything.
    pub fn is_transient(&self) -> bool {
        matches!(self.kind, ErrorKind::Network | ErrorKind::Timeout | ErrorKind::SourceChanged)
    }
    /// The connection itself is suspect, so the next attempt needs a new one.
    pub fn is_connection(&self) -> bool {
        matches!(self.kind, ErrorKind::Network | ErrorKind::Timeout)
    }
    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Invalid, message)
    }
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Internal, message)
    }
    pub fn network(message: impl Into<String>) -> Self {
        Self::new(ErrorKind::Network, message).hint("Check your connection, then try again.")
    }
    pub fn cancelled() -> Self {
        Self::new(ErrorKind::Cancelled, "Stopped.")
    }
    pub fn not_found(path: &str) -> Self {
        // Paths on this PC are shown the way Windows writes them.
        let local = cfg!(windows) && path.as_bytes().get(1) == Some(&b':');
        let path = if local { path.replace('/', "\\") } else { path.to_string() };
        Self::new(ErrorKind::NotFound, format!("“{path}” was not found."))
            .hint("It may have been moved, renamed or deleted.")
    }
    pub fn unsupported(what: &str) -> Self {
        Self::new(ErrorKind::Unsupported, format!("This server does not support {what}."))
    }
}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        use std::io::ErrorKind as K;
        match e.kind() {
            K::NotFound => Self::new(ErrorKind::NotFound, "The file or folder no longer exists.")
                .hint("Refresh the folder to see what is there now."),
            K::PermissionDenied => {
                Self::new(ErrorKind::PermissionDenied, format!("{} refused access to this file or folder.", crate::platform::SYSTEM))
                    .hint("Close other programs using it, or check its permissions.")
            }
            K::AlreadyExists => Self::new(ErrorKind::AlreadyExists, "Something with this name already exists."),
            K::StorageFull => Self::new(ErrorKind::NoSpace, "The disk is full.")
                .hint("Free some space, then retry the transfer."),
            K::TimedOut => Self::new(ErrorKind::Timeout, "The server took too long to answer.")
                .hint("Try again in a moment."),
            K::ConnectionRefused => Self::new(ErrorKind::Network, "The server refused the connection.")
                .hint("Check the address and port, and that the server is running."),
            K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe | K::UnexpectedEof | K::NotConnected => {
                Self::network("The connection was lost.")
            }
            _ => {
                // 32: in use by another process, 33: locked region.
                if matches!(e.raw_os_error(), Some(32 | 33)) && cfg!(windows) {
                    Self::new(ErrorKind::PermissionDenied, "Another program is using this file.")
                        .hint("Close it there, then try again.")
                } else {
                    Self::new(ErrorKind::Internal, format!("The operation failed: {e}"))
                }
            }
        }
    }
}

impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        Self::internal(format!("Ferrybox could not read its own database: {e}"))
            .hint("Restart Ferrybox. If it keeps happening, export your data from Settings.")
    }
}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        Self::internal(format!("Some saved data could not be read: {e}"))
    }
}
