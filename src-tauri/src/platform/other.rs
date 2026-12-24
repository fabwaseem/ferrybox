// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! macOS and Linux. Built and tested by machines, not yet tried by a person.

use crate::core::remote::local::native;
use crate::error::{AppError, Result};
use std::path::Path;
use std::process::Command;

fn show(what: impl AsRef<std::ffi::OsStr>) -> Result<()> {
    open::that_detached(what).map_err(|_| AppError::invalid("There is no program to open this."))
}

pub fn open_url(url: &str) -> Result<()> {
    if !url.starts_with("https://") {
        return Err(AppError::invalid("Only secure web addresses can be opened."));
    }
    show(url)
}

/// Runs a helper and says whether it worked.
fn run(c: &mut Command) -> bool {
    c.output().is_ok_and(|o| o.status.success())
}

fn text_editor(file: &Path) -> bool {
    if cfg!(target_os = "macos") {
        return run(Command::new("open").arg("-t").arg(file));
    }
    let Ok(o) = Command::new("xdg-mime").args(["query", "default", "text/plain"]).output() else { return false };
    let app = String::from_utf8_lossy(&o.stdout).trim().to_string();
    !app.is_empty() && !app.starts_with('-') && run(Command::new("gtk-launch").arg(app).arg(file))
}

/// Open a downloaded file for editing. A server chooses the file's name, so it
/// must never be started as a program: anything that is not a known document
/// type goes to the text editor.
pub fn edit_file(p: &str, editor: &str) -> Result<()> {
    // Automated tests must not open windows on somebody's screen.
    #[cfg(debug_assertions)]
    if std::env::var_os("FERRYBOX_TEST_NO_EDITOR").is_some() {
        return Ok(());
    }
    let file = native(p);
    let editor = editor.trim();
    if !editor.is_empty() {
        let program = Path::new(editor);
        if !program.is_absolute() || !program.exists() {
            return Err(AppError::invalid("The editor chosen in Settings was not found.").hint("Pick it again in Settings."));
        }
        if program.extension().is_some_and(|e| e == "app") {
            Command::new("open").arg("-a").arg(program).arg(&file).spawn()?;
        } else {
            Command::new(program).arg(&file).spawn()?;
        }
        return Ok(());
    }
    if super::is_document(&file) {
        return show(&file);
    }
    if text_editor(&file) {
        Ok(())
    } else {
        Err(AppError::invalid("No text editor was found.").hint("Choose one in Settings."))
    }
}

/// Show a file in Finder, or open its folder.
pub fn reveal(p: &str) -> Result<()> {
    let file = native(p);
    if !file.exists() {
        return Err(AppError::not_found(p));
    }
    if cfg!(target_os = "macos") {
        Command::new("open").arg("-R").arg(&file).spawn()?;
        return Ok(());
    }
    show(file.parent().unwrap_or(&file))
}

/// Move local files to the trash.
pub fn recycle(paths: &[String]) -> Result<()> {
    let list: Vec<_> = paths.iter().map(|p| native(p)).collect();
    for n in &list {
        std::fs::symlink_metadata(n)?;
    }
    trash::delete_all(&list).map_err(|e| {
        tracing::warn!(error = %e, "moving to the trash failed");
        AppError::invalid("Not everything could be moved to the trash.").hint("The drive may have no trash, or you may not own these files.")
    })
}
