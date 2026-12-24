// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! WinSCP keeps sessions in `WinSCP.ini` or in the registry, with the same names.

use super::Found;
use crate::core::remote::{ftp::FtpSecurity, path};
use crate::core::sites::{AuthKind, Protocol, SiteConfig};
use crate::error::{AppError, Result};
use percent_encoding::percent_decode_str;
use std::collections::HashMap;

fn decode(s: &str) -> String {
    let s = percent_decode_str(s).decode_utf8_lossy().into_owned();
    // Values with special characters start with a byte order mark.
    s.trim_start_matches('\u{feff}').to_string()
}

/// `values` are raw: percent-encoded text, numbers as decimal strings.
pub fn session(name: &str, values: &HashMap<String, String>) -> Option<Found> {
    let get = |k: &str| values.get(k).map(|v| decode(v)).unwrap_or_default();
    let host = get("HostName");
    if host.is_empty() {
        return None;
    }
    let mut c = SiteConfig { user: get("UserName"), ..Default::default() };
    let tls = get("Ftps");
    let mut note = None;
    match get("FSProtocol").as_str() {
        "5" => {
            c.protocol = Protocol::Ftp;
            (c.security, c.port) = match tls.as_str() {
                "1" => (FtpSecurity::Implicit, 990),
                "2" | "3" => (FtpSecurity::Explicit, 21),
                _ => (FtpSecurity::None, 21),
            };
        }
        "6" => {
            c.protocol = Protocol::Webdav;
            c.port = if tls.is_empty() || tls == "0" { 80 } else { 443 };
        }
        "7" => {
            c.protocol = Protocol::S3;
            c.port = 443;
            note = Some("Check the region and add the secret key.".into());
        }
        "0" => note = Some("Was set to SCP. Ferrybox uses SFTP.".into()),
        _ => {}
    }
    if let Ok(p) = get("PortNumber").parse() {
        c.port = p;
    }
    let dir = path::normalize(&get("RemoteDirectory"), false).ok().filter(|d| d != "/").unwrap_or_default();
    match c.protocol {
        Protocol::Webdav => {
            let scheme = if c.port == 80 { "http" } else { "https" };
            c.host = format!("{scheme}://{host}:{}", c.port);
        }
        Protocol::S3 => {
            if host.ends_with("amazonaws.com") {
                c.preset = "aws".into();
            } else {
                c.host = format!("https://{host}");
                c.path_style = true;
            }
        }
        _ => c.host = host,
    }
    c.remote_dir = dir;
    c.local_dir = path::normalize(&get("LocalDirectory"), true).ok().filter(|d| d != "/").unwrap_or_default();
    let key = get("PublicKeyFile");
    if !key.is_empty() {
        c.auth = AuthKind::Key;
        c.key_path = key;
    }
    if values.contains_key("Password") || values.contains_key("PasswordPlain") {
        // They are only scrambled, but digging them out is not our business.
        note = Some("Its password stays in WinSCP. Ferrybox asks when you connect.".into());
    }
    Some(Found { note, ..Found::new(decode(name).replace('/', " / "), c) })
}

pub fn parse(ini: &str) -> Result<Vec<Found>> {
    let mut out = vec![];
    let mut current: Option<(String, HashMap<String, String>)> = None;
    let mut finish = |s: Option<(String, HashMap<String, String>)>| {
        if let Some((n, v)) = s {
            out.extend(session(&n, &v));
        }
    };
    let mut any = false;
    for line in ini.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            any = true;
            finish(current.take());
            current = section.strip_prefix("Sessions\\").filter(|n| *n != "Default%20Settings").map(|n| (n.to_string(), HashMap::new()));
        } else if let (Some((_, v)), Some((k, val))) = (&mut current, line.split_once('=')) {
            v.insert(k.to_string(), val.to_string());
        }
    }
    finish(current);
    if any { Ok(out) } else { Err(AppError::invalid("This is not a WinSCP settings file.").hint("Choose WinSCP.ini or a file WinSCP exported.")) }
}

/// WinSCP runs on Windows only. Its settings file can still be read anywhere.
#[cfg(not(windows))]
pub fn from_registry() -> Result<Vec<Found>> {
    Err(AppError::invalid("WinSCP keeps its sessions on Windows.").hint("Export them there and choose the file here."))
}

/// Sessions of an installed WinSCP. Called only when the user chooses this source.
#[cfg(windows)]
pub fn from_registry() -> Result<Vec<Found>> {
    use winreg::enums::HKEY_CURRENT_USER;
    let root = winreg::RegKey::predef(HKEY_CURRENT_USER)
        .open_subkey("Software\\Martin Prikryl\\WinSCP 2\\Sessions")
        .map_err(|_| AppError::invalid("No WinSCP sessions were found on this PC.").hint("If you use the portable version, choose its WinSCP.ini instead."))?;
    let mut out = vec![];
    for name in root.enum_keys().flatten().filter(|n| n != "Default%20Settings") {
        let Ok(k) = root.open_subkey(&name) else { continue };
        let values = k.enum_values().flatten().map(|(n, v)| (n, v.to_string().trim_matches('"').to_string())).collect();
        out.extend(session(&name, &values));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_an_ini_file() {
        let ini = "[Configuration]\nA=1\n[Sessions\\Default%20Settings]\nHostName=no\n[Sessions\\Clients/My%20Shop]\nHostName=shop.example.com\nPortNumber=2200\nUserName=web%40shop\nPublicKeyFile=C:%5Ckeys%5Cshop.ppk\nRemoteDirectory=/srv/www\nPassword=A35C\n[Sessions\\f]\nHostName=f.example.com\nFSProtocol=5\nFtps=1\nPortNumber=990\n[Sessions\\dav]\nHostName=d.example.com\nFSProtocol=6\nFtps=1\nPortNumber=443\n";
        let f = parse(ini).unwrap();
        assert_eq!(f.len(), 3);
        assert_eq!((f[0].name.as_str(), f[0].config.user.as_str(), f[0].config.port), ("Clients / My Shop", "web@shop", 2200));
        assert_eq!((f[0].config.auth, f[0].config.key_path.as_str()), (AuthKind::Key, "C:\\keys\\shop.ppk"));
        assert!(!f[0].has_password && f[0].note.as_deref().unwrap().contains("stays in WinSCP"));
        assert_eq!(f[1].config.security, FtpSecurity::Implicit);
        assert_eq!(f[2].config.host, "https://d.example.com:443");
        assert!(parse("hello").is_err());
    }
}
