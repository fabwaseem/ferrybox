// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Paths are always absolute, use `/`, and never end in one except the root.
//! Local Windows paths look like `C:/Users/me`; their root `/` lists the drives.

use crate::error::{AppError, Result};

pub fn is_root(p: &str) -> bool {
    p.is_empty() || p == "/"
}

fn is_drive(p: &str) -> bool {
    p.len() == 2 && p.as_bytes()[1] == b':' && p.as_bytes()[0].is_ascii_alphabetic()
}

pub fn name(p: &str) -> &str {
    let p = p.trim_end_matches('/');
    p.rsplit('/').next().unwrap_or("")
}

pub fn parent(p: &str) -> String {
    let p = p.trim_end_matches('/');
    if is_drive(p) {
        return "/".into();
    }
    match p.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => p[..i].to_string(),
    }
}

pub fn join(dir: &str, name: &str) -> String {
    if dir == "/" {
        if is_drive(name) { name.to_string() } else { format!("/{name}") }
    } else {
        format!("{}/{name}", dir.trim_end_matches('/'))
    }
}

/// `child` relative to `base`, without a leading slash.
pub fn relative<'a>(base: &str, child: &'a str) -> Option<&'a str> {
    if is_root(base) {
        return Some(child.trim_start_matches('/'));
    }
    let rest = child.strip_prefix(base.trim_end_matches('/'))?;
    if rest.is_empty() { Some("") } else { rest.strip_prefix('/') }
}

pub fn is_inside(base: &str, child: &str) -> bool {
    relative(base, child).is_some()
}

/// Accept what people type: backslashes, `.` and `..`, doubled slashes.
pub fn normalize(p: &str, local: bool) -> Result<String> {
    if p.contains('\0') {
        return Err(AppError::invalid("That path contains a character that is not allowed."));
    }
    if local && !cfg!(windows) && !p.is_empty() && !p.starts_with('/') {
        return Err(AppError::invalid("Type a full path that starts with a slash, such as /home/me/sites."));
    }
    // Drives, shares and backslashes exist on Windows only.
    let local = local && cfg!(windows);
    let owned;
    let p = if local {
        owned = p.trim().trim_matches('"').replace('\\', "/");
        owned.as_str()
    } else {
        p
    };
    let unc = local && p.starts_with("//");
    let mut out: Vec<&str> = vec![];
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                // Never climb above a drive or a share.
                let floor = if unc { 2 } else { usize::from(out.first().is_some_and(|d| local && is_drive(d))) };
                if out.len() > floor {
                    out.pop();
                }
            }
            part => out.push(part),
        }
    }
    if local && out.first().is_some_and(|d| is_drive(d)) {
        return Ok(out.join("/"));
    }
    if local && !unc && !out.is_empty() {
        return Err(AppError::invalid("Type a full path that starts with a drive, such as C:\\Sites."));
    }
    let lead = if unc { "//" } else { "/" };
    Ok(format!("{lead}{}", out.join("/")))
}

/// A name a user or a server gave us, used as exactly one path segment.
pub fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name == "." || name == ".." || name.contains('/') || name.contains('\0') {
        return Err(AppError::invalid("That name cannot be used.").hint("Use a name without slashes."));
    }
    Ok(())
}

/// Same, for names created on this computer.
pub fn check_local_name(name: &str) -> Result<()> {
    check_name(name)?;
    if safe_local_name(name) != name {
        return Err(AppError::invalid(format!("{} does not allow that name.", crate::platform::SYSTEM))
            .hint(if cfg!(windows) { "Avoid < > : \" / \\ | ? * and names ending in a dot or space." } else { "Use a name without slashes." }));
    }
    Ok(())
}

/// Turn a server's file name into one Windows accepts. This is also what stops a
/// hostile server from writing outside the chosen folder with `..\\`.
pub fn safe_local_name(name: &str) -> String {
    if !cfg!(windows) {
        return match name {
            "" => "_".into(),
            "." | ".." => "_".repeat(name.len()),
            _ => name.replace(['/', '\0'], "_"),
        };
    }
    let mut s: String = name
        .chars()
        .map(|c| if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    let kept = s.trim_end_matches(['.', ' ']).len();
    let tail = s.len() - kept;
    s.truncate(kept);
    s.push_str(&"_".repeat(tail));
    let stem = s.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || (stem.chars().count() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.chars().last().is_some_and(|c| matches!(c, '1'..='9' | '¹' | '²' | '³')));
    if reserved {
        s.insert(0, '_');
    }
    if s.is_empty() { "_".into() } else { s }
}

/// `report.pdf` → `report (2).pdf`
pub fn numbered(name: &str, n: u32) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => format!("{} ({n}){}", &name[..i], &name[i..]),
        _ => format!("{name} ({n})"),
    }
}

fn cut(name: &str, max: usize) -> &str {
    let mut end = name.len().min(max);
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    &name[..end]
}

pub const PART_SUFFIX: &str = ".ferrypart";
pub const BACKUP_SUFFIX: &str = ".ferryold";

/// Temporary sibling used while a file is being written.
pub fn temp_path(target: &str, tag: &str) -> String {
    join(&parent(target), &format!(".{}.{tag}{PART_SUFFIX}", cut(name(target), 180)))
}
pub fn backup_path(target: &str, tag: &str) -> String {
    join(&parent(target), &format!(".{}.{tag}{BACKUP_SUFFIX}", cut(name(target), 180)))
}
pub fn is_ours(name: &str) -> bool {
    name.starts_with('.') && (name.ends_with(PART_SUFFIX) || name.ends_with(BACKUP_SUFFIX))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parents_and_joins() {
        assert_eq!(parent("/a/b"), "/a");
        assert_eq!(parent("/a"), "/");
        assert_eq!(parent("C:/x"), "C:");
        assert_eq!(parent("C:"), "/");
        assert_eq!(join("/", "a"), "/a");
        assert_eq!(join("/", "C:"), "C:");
        assert_eq!(join("C:", "x"), "C:/x");
        assert_eq!(relative("/a", "/a/b/c"), Some("b/c"));
        assert_eq!(relative("/a", "/ab"), None);
    }

    #[cfg(not(windows))]
    #[test]
    fn unix_paths_and_names_keep_what_is_allowed_there() {
        assert_eq!(normalize("/home/me/../x//", true).unwrap(), "/home/x");
        assert_eq!(normalize("/a\\b", true).unwrap(), "/a\\b");
        assert_eq!(normalize("/../..", true).unwrap(), "/");
        assert!(normalize("relative", true).is_err());
        assert_eq!(safe_local_name("a:b?.txt"), "a:b?.txt");
        assert_eq!(safe_local_name("../x"), ".._x");
        assert_eq!(safe_local_name(".."), "__");
    }

    #[cfg(windows)]
    #[test]
    fn normalizes_what_people_type() {
        assert_eq!(normalize("C:\\Users\\me\\..\\x\\", true).unwrap(), "C:/Users/x");
        assert_eq!(normalize("C:\\..\\..", true).unwrap(), "C:");
        assert_eq!(normalize("\\\\nas\\share\\..\\..\\..", true).unwrap(), "//nas/share");
        assert!(normalize("relative", true).is_err());
    }

    #[test]
    fn server_paths_are_the_same_everywhere() {
        assert_eq!(normalize("/var//www/./html/", false).unwrap(), "/var/www/html");
        assert_eq!(normalize("/../..", false).unwrap(), "/");
        assert_eq!(normalize("/back\\slash", false).unwrap(), "/back\\slash");
        assert!(check_name("a/b").is_err());
    }

    #[cfg(windows)]
    #[test]
    fn hostile_names_stay_in_their_folder() {
        assert_eq!(safe_local_name("..\\..\\evil.exe"), ".._.._evil.exe");
        assert_eq!(safe_local_name(".."), "__");
        assert_eq!(safe_local_name("a:b?.txt"), "a_b_.txt");
        assert_eq!(safe_local_name("con.txt"), "_con.txt");
        assert_eq!(safe_local_name("COM¹"), "_COM¹");
        assert_eq!(safe_local_name("trailing. "), "trailing__");
        assert_eq!(safe_local_name("ünï.txt"), "ünï.txt");
    }

    #[test]
    fn temp_names_are_siblings_and_recognised() {
        let t = temp_path("/a/b.txt", "1f");
        assert_eq!(t, "/a/.b.txt.1f.ferrypart");
        assert!(is_ours(name(&t)));
        let long = format!("/a/{}", "é".repeat(127));
        assert!(name(&temp_path(&long, "ffff")).len() < 255);
        assert_eq!(numbered("a.tar.gz", 2), "a.tar (2).gz");
        assert_eq!(numbered(".env", 2), ".env (2)");
    }
}
