// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! `sitemanager.xml`

use super::Found;
use crate::core::remote::{ftp::FtpSecurity, path};
use crate::core::sites::{AuthKind, Protocol, SiteConfig};
use crate::error::{AppError, Result};
use base64::Engine;
use quick_xml::events::Event;
use std::collections::HashMap;

/// FileZilla writes `/var/www` as `1 0 3 var 3 www`: the type, an empty prefix,
/// then each part with its length in front.
fn remote_dir(raw: &str) -> String {
    let mut rest = raw.splitn(3, ' ').nth(2).unwrap_or("");
    let mut out = String::new();
    while let Some((n, tail)) = rest.split_once(' ') {
        let Ok(n) = n.parse::<usize>() else { break };
        // The length counts characters, not bytes.
        let end = tail.char_indices().nth(n).map_or(tail.len(), |(i, _)| i);
        out.push('/');
        out.push_str(&tail[..end]);
        rest = tail[end..].trim_start_matches(' ');
    }
    path::normalize(&out, false).unwrap_or_default()
}

fn build(folder: &[String], v: &HashMap<String, String>, pass_encoding: &str) -> Option<Found> {
    let get = |k: &str| v.get(k).map(|s| s.trim().to_string()).unwrap_or_default();
    let mut c = SiteConfig { host: get("Host"), user: get("User"), remote_dir: remote_dir(&get("RemoteDir")), ..Default::default() };
    c.local_dir = path::normalize(&get("LocalDir"), true).ok().filter(|d| d != "/").unwrap_or_default();
    let port = get("Port").parse().unwrap_or(0);
    (c.protocol, c.security, c.port) = match get("Protocol").as_str() {
        "" | "0" | "4" => (Protocol::Ftp, FtpSecurity::Explicit, 21),
        "1" => (Protocol::Sftp, FtpSecurity::Explicit, 22),
        "3" => (Protocol::Ftp, FtpSecurity::Implicit, 990),
        "6" => (Protocol::Ftp, FtpSecurity::None, 21),
        // Web, cloud drives and the like have no counterpart here.
        _ => return None,
    };
    if port != 0 {
        c.port = port;
    }
    let mut note = None;
    match get("Logontype").as_str() {
        "0" => c.user = "anonymous".into(),
        "5" => {
            c.auth = AuthKind::Key;
            c.key_path = get("Keyfile");
        }
        "3" => note = Some("FileZilla asks interactively for this one. Ferrybox asks for a password.".to_string()),
        _ => {}
    }
    let mut name = get("Name");
    if name.is_empty() {
        name.clone_from(&c.host);
    }
    let name = folder.iter().map(|f| f.trim()).chain([name.as_str()]).collect::<Vec<_>>().join(" / ");
    let raw = get("Pass");
    let password = match pass_encoding {
        _ if raw.is_empty() => None,
        "base64" => base64::engine::general_purpose::STANDARD.decode(&raw).ok().and_then(|b| String::from_utf8(b).ok()),
        "crypt" => {
            note = Some("The password is locked with FileZilla's master password and cannot be read.".into());
            None
        }
        _ => Some(raw),
    };
    Some(Found { has_password: password.is_some(), password, note, ..Found::new(name, c) })
}

pub fn parse(xml: &str) -> Result<Vec<Found>> {
    let bad = |_| AppError::invalid("This is not a FileZilla site file.").hint("Choose sitemanager.xml, or a file FileZilla exported.");
    let mut r = quick_xml::Reader::from_str(xml);
    let mut out = vec![];
    let mut folders: Vec<String> = vec![];
    let mut server: Option<(HashMap<String, String>, String)> = None;
    let mut tag = String::new();
    let mut found_root = false;
    let push = |text: &str, tag: &str, folders: &mut Vec<String>, server: &mut Option<(HashMap<String, String>, String)>| match server {
        Some((v, _)) if !tag.is_empty() => v.entry(tag.to_string()).or_default().push_str(text),
        None if tag == "Folder" => {
            if let Some(f) = folders.last_mut() {
                f.push_str(text);
            }
        }
        _ => {}
    };
    loop {
        match r.read_event().map_err(|_| bad(()))? {
            Event::Start(e) => {
                let n = e.local_name().as_ref().to_string();
                match n.as_str() {
                    "FileZilla3" => found_root = true,
                    "Folder" => folders.push(String::new()),
                    "Server" => server = Some(Default::default()),
                    "Pass" => {
                        let enc = e.try_get_attribute("encoding").ok().flatten().map(|a| a.value.to_string()).unwrap_or_default();
                        if let Some(s) = &mut server {
                            s.1 = enc;
                        }
                    }
                    _ => {}
                }
                tag = n;
            }
            Event::Text(t) => push(&t, &tag, &mut folders, &mut server),
            Event::GeneralRef(g) => {
                let text = match g.resolve_char_ref() {
                    Ok(Some(c)) => c.to_string(),
                    _ => quick_xml::escape::resolve_predefined_entity(&g).unwrap_or_default().to_string(),
                };
                push(&text, &tag, &mut folders, &mut server);
            }
            Event::End(e) => {
                match e.local_name().as_ref() {
                    "Folder" => {
                        folders.pop();
                    }
                    "Server" => {
                        if let Some((v, enc)) = server.take() {
                            out.extend(build(&folders, &v, &enc));
                        }
                    }
                    _ => {}
                }
                tag.clear();
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if found_root { Ok(out) } else { Err(bad(())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = r#"<?xml version="1.0"?><FileZilla3 version="3.6"><Servers>
    <Folder expanded="1">Clients &amp; co
      <Server><Host>sftp.example.com</Host><Port>2222</Port><Protocol>1</Protocol><Type>0</Type><User>web</User>
        <Pass encoding="base64">czNjcmV0</Pass><Logontype>1</Logontype><Name>Shop</Name>
        <LocalDir>C:\Sites\shop</LocalDir><RemoteDir>1 0 3 var 3 www 8 my files</RemoteDir></Server></Folder>
    <Server><Host>ftp.example.com</Host><Port>21</Port><Protocol>0</Protocol><Logontype>0</Logontype><Name>Public</Name></Server>
    <Server><Host>key.example.com</Host><Port>22</Port><Protocol>1</Protocol><Logontype>5</Logontype><User>me</User><Keyfile>C:\k.ppk</Keyfile><Name>K</Name></Server>
    <Server><Host>x</Host><Protocol>10</Protocol><Name>Cloud</Name></Server>
    </Servers></FileZilla3>"#;

    #[test]
    fn reads_folders_paths_and_counts_passwords() {
        let f = parse(XML).unwrap();
        assert_eq!(f.len(), 3);
        assert_eq!(f[0].name, "Clients & co / Shop");
        assert_eq!((f[0].config.port, f[0].config.remote_dir.as_str()), (2222, "/var/www/my files"));
        // A Windows folder means nothing on other systems and is left out there.
        assert_eq!(f[0].config.local_dir, if cfg!(windows) { "C:/Sites/shop" } else { "" });
        assert_eq!(f[0].password.as_deref(), Some("s3cret"));
        assert!(!serde_json::to_string(&f[0]).unwrap().contains("s3cret"), "the password must not reach the UI");
        assert_eq!((f[1].config.user.as_str(), f[1].config.security), ("anonymous", FtpSecurity::Explicit));
        assert_eq!((f[2].config.auth, f[2].config.key_path.as_str()), (AuthKind::Key, "C:\\k.ppk"));
        assert!(parse("<other/>").is_err());
    }
}
