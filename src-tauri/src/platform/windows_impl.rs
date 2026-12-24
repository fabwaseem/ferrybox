// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use crate::core::remote::local::native;
use crate::error::{AppError, Result};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows::Win32::UI::Shell::{FO_DELETE, FOF_ALLOWUNDO, FOF_NOCONFIRMATION, FOF_NOERRORUI, FOF_SILENT, SHFILEOPSTRUCTW, SHFileOperationW, ShellExecuteW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
use windows::core::{PCWSTR, w};

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain([0]).collect()
}

fn shell_open(target: &std::ffi::OsStr) -> Result<()> {
    let t = wide(target);
    // Safe: both strings end in NUL and outlive the call.
    let code = unsafe { ShellExecuteW(None, w!("open"), PCWSTR(t.as_ptr()), None, None, SW_SHOWNORMAL) };
    if code.0 as usize > 32 { Ok(()) } else { Err(AppError::invalid("Windows has no program to open this.")) }
}

pub fn open_url(url: &str) -> Result<()> {
    if !url.starts_with("https://") {
        return Err(AppError::invalid("Only secure web addresses can be opened."));
    }
    shell_open(url.as_ref())
}

/// Open a downloaded file for editing. A server chooses the file's name, so it
/// must never be started as a program: `.exe`, `.bat` or `.js` files go to a text
/// editor like everything else that is not a known document type.
pub fn edit_file(p: &str, editor: &str) -> Result<()> {
    // Automated tests must not open windows on somebody's screen.
    #[cfg(debug_assertions)]
    if std::env::var_os("FERRYBOX_TEST_NO_EDITOR").is_some() {
        return Ok(());
    }
    let file = native(p);
    if !editor.trim().is_empty() {
        let program = Path::new(editor.trim());
        let ok = program.is_absolute() && program.is_file() && program.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        if !ok {
            return Err(AppError::invalid("The editor chosen in Settings was not found.").hint("Pick its .exe file again in Settings."));
        }
        std::process::Command::new(program).arg(&file).spawn()?;
        return Ok(());
    }
    if super::is_document(&file) {
        return shell_open(file.as_os_str());
    }
    let windir = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    std::process::Command::new(Path::new(&windir).join("System32\\notepad.exe")).arg(&file).spawn()?;
    Ok(())
}

/// Show a file in Explorer.
pub fn reveal(p: &str) -> Result<()> {
    use std::os::windows::process::CommandExt;
    let file = native(p);
    let s = file.to_string_lossy();
    if s.contains('"') || !file.exists() {
        return Err(AppError::not_found(p));
    }
    // Explorer wants the quotes around the path only, not around the whole argument.
    std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{s}\"")).spawn()?;
    Ok(())
}

/// Move local files to the Recycle Bin.
pub fn recycle(paths: &[String]) -> Result<()> {
    let mut list: Vec<u16> = vec![];
    for p in paths {
        let n = native(p);
        std::fs::symlink_metadata(&n)?;
        list.extend(wide(n.as_os_str()));
    }
    list.push(0);
    let mut op = SHFILEOPSTRUCTW {
        wFunc: FO_DELETE,
        pFrom: PCWSTR(list.as_ptr()),
        fFlags: (FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI | FOF_SILENT).0 as u16,
        ..Default::default()
    };
    // Safe: the list is double-NUL terminated and outlives the call.
    let code = unsafe { SHFileOperationW(&mut op) };
    if code == 0 && !op.fAnyOperationsAborted.as_bool() {
        Ok(())
    } else {
        Err(AppError::invalid("Windows could not move everything to the Recycle Bin.").hint("A file may be open in another program, or the drive may have no Recycle Bin."))
    }
}

/// Only Windows 11 has snap layouts on the maximise button.
pub fn is_windows_11() -> bool {
    winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE)
        .open_subkey("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion")
        .and_then(|k| k.get_value::<String, _>("CurrentBuildNumber"))
        .is_ok_and(|b| b.parse::<u32>().is_ok_and(|b| b >= 22_000))
}
