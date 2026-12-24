// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! `~/.ssh/config`

use super::Found;
use crate::core::remote::path;
use crate::core::sites::{AuthKind, SiteConfig};

struct Block {
    patterns: Vec<String>,
    values: Vec<(String, String)>,
}

fn glob(p: &[u8], s: &[u8]) -> bool {
    match (p.first(), s.first()) {
        (None, None) => true,
        (Some(b'*'), _) => glob(&p[1..], s) || (!s.is_empty() && glob(p, &s[1..])),
        (Some(b'?'), Some(_)) => glob(&p[1..], &s[1..]),
        (Some(a), Some(b)) if a.eq_ignore_ascii_case(b) => glob(&p[1..], &s[1..]),
        _ => false,
    }
}

fn applies(b: &Block, host: &str) -> bool {
    let hit = |p: &str| glob(p.as_bytes(), host.as_bytes());
    !b.patterns.iter().any(|p| p.strip_prefix('!').is_some_and(hit)) && b.patterns.iter().any(|p| !p.starts_with('!') && hit(p))
}

fn words(s: &str) -> Vec<String> {
    let mut out = vec![];
    let (mut cur, mut quoted) = (String::new(), false);
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `home` replaces `~` in key paths.
pub fn parse(text: &str, home: &str, windows_user: &str) -> Vec<Found> {
    // Lines before the first Host apply to everything.
    let mut blocks = vec![Block { patterns: vec!["*".into()], values: vec![] }];
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(i) = line.find(|c: char| c.is_whitespace() || c == '=') else { continue };
        let (k, v) = (line[..i].to_lowercase(), line[i..].trim_start_matches(|c: char| c.is_whitespace() || c == '='));
        match k.as_str() {
            "host" => blocks.push(Block { patterns: words(v), values: vec![] }),
            // Conditions of Match blocks cannot be judged here, so they never apply.
            "match" => blocks.push(Block { patterns: vec![], values: vec![] }),
            _ => {
                if let (Some(b), Some(v)) = (blocks.last_mut(), words(v).into_iter().next()) {
                    b.values.push((k, v));
                }
            }
        }
    }
    let mut names: Vec<&String> = vec![];
    for p in blocks.iter().skip(1).flat_map(|b| &b.patterns) {
        if !p.contains(['*', '?', '!']) && !names.contains(&p) {
            names.push(p);
        }
    }
    names
        .into_iter()
        .map(|name| {
            // The first value found wins, as in OpenSSH.
            let get = |k: &str| blocks.iter().filter(|b| applies(b, name)).flat_map(|b| &b.values).find(|(n, _)| n == k).map(|(_, v)| v.clone());
            let mut c = SiteConfig {
                host: get("hostname").map_or_else(|| name.clone(), |h| h.replace("%h", name)),
                user: get("user").unwrap_or_else(|| windows_user.into()),
                port: get("port").and_then(|p| p.parse().ok()).unwrap_or(22),
                auth: AuthKind::Agent,
                ..Default::default()
            };
            if let Some(k) = get("identityfile") {
                let k = if let Some(rest) = k.strip_prefix("~/").or_else(|| k.strip_prefix("%d/")) { format!("{home}/{rest}") } else { k };
                c.auth = AuthKind::Key;
                c.key_path = path::normalize(&k, true).unwrap_or(k);
            }
            let jump = get("proxyjump").filter(|j| j != "none").or_else(|| get("proxycommand").filter(|j| j != "none"));
            let note = jump.map(|_| "Connects through another host, which Ferrybox cannot do. It works if the server is reachable directly.".into());
            Found { note, ..Found::new(name.clone(), c) }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_openssh_rules() {
        let f = parse(
            "# c\nHost web web2\n  HostName %h.example.com\n  User deploy\n  IdentityFile ~/.ssh/id_web\nHost inner\n HostName=10.0.0.5\n ProxyJump web\n Port 2200\nHost *.lan !x.lan\n User nobody\nMatch user root\n Port 1\nHost *\n User fallback\n",
            "C:/Users/me",
            "me",
        );
        let names: Vec<_> = f.iter().map(|x| x.name.as_str()).collect();
        assert_eq!(names, ["web", "web2", "inner"]);
        assert_eq!((f[0].config.host.as_str(), f[0].config.user.as_str()), ("web.example.com", "deploy"));
        assert_eq!(f[0].config.key_path, "C:/Users/me/.ssh/id_web");
        assert_eq!((f[2].config.port, f[2].config.user.as_str(), f[2].config.auth), (2200, "fallback", AuthKind::Agent));
        assert!(f[2].note.is_some() && f[0].note.is_none());
    }
}
