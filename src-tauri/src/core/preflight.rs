// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! A look at what is about to be delivered, for the faults that only show once
//! a site is live: links to files that are not there, names that differ in
//! upper and lower case, private files, and files that became empty.

use super::remote::path;
use super::sync::{Action, SyncRow, matches};
use regex::Regex;
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum Finding {
    /// The page works on Windows and breaks on a server that tells `A` from `a`.
    Case { path: String, link: String, real: String },
    Missing { path: String, link: String },
    Private { path: String, why: &'static str },
    /// An empty file would replace one that is not.
    Empty { path: String },
}

pub const MOST: usize = 200;
/// Larger pages are not read; they are rarely written by hand.
pub const PAGE_LIMIT: u64 = 1024 * 1024;

/// What the receiving side will hold afterwards.
pub fn after(rows: &[SyncRow], same: &[(String, String)], root: &str, to_right: bool) -> HashSet<String> {
    let mut out: HashSet<String> = same.iter().map(|(l, r)| if to_right { r } else { l }.clone()).collect();
    for r in rows.iter().filter(|r| !r.dir) {
        let there = if to_right { &r.right } else { &r.left };
        let gone = std::matches!(r.action, Action::DeleteLeft | Action::DeleteRight);
        let comes = r.action == if to_right { Action::CopyRight } else { Action::CopyLeft };
        // A file that is replaced keeps the name it has there.
        let name = there.as_ref().and_then(|e| path::relative(root, &e.path)).unwrap_or(&r.path);
        if comes || (there.is_some() && !gone) {
            out.insert(name.to_string());
        }
    }
    out
}

pub fn is_page(p: &str) -> bool {
    let p = p.to_ascii_lowercase();
    [".html", ".htm", ".css"].iter().any(|e| p.ends_with(e))
}

/// Files that should not be readable by every visitor.
pub fn private(p: &str) -> Option<&'static str> {
    let low = p.to_ascii_lowercase();
    let name = low.rsplit('/').next().unwrap_or(&low);
    let ends = |x: &[&str]| x.iter().any(|e| name.ends_with(e));
    if low.split('/').any(|d| std::matches!(d, ".git" | ".svn" | ".hg")) {
        return Some("The history of the project, with everything ever in it.");
    }
    if (name == ".env" || name.starts_with(".env.")) && !ends(&[".example", ".sample", ".template"]) {
        return Some("Often holds passwords and keys.");
    }
    if ends(&[".pem", ".key", ".ppk", ".p12", ".pfx", ".kdbx"]) || std::matches!(name, "id_rsa" | "id_ed25519" | "id_ecdsa" | "id_dsa") {
        return Some("Looks like a private key.");
    }
    if ends(&[".sql", ".sqlite", ".sqlite3", ".bak", ".old", ".swp"]) || (name.starts_with("wp-config") && !name.ends_with(".php")) {
        return Some("Looks like a backup or a database.");
    }
    None
}

static HTML: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"(?is)<!--.*?-->|<script\b[^>]*>(?:.*?)</script>|<base\b|\s(?:src|href|poster)\s*=\s*(?:"([^"<>]*)"|'([^'<>]*)')"#).ok());
static SCRIPT: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"(?is)^<script\b[^>]*?\ssrc\s*=\s*(?:"([^"<>]*)"|'([^'<>]*)')"#).ok());
static CSS: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r#"(?is)/\*.*?\*/|url\(\s*(?:"([^"]*)"|'([^']*)'|([^"')\s]*))\s*\)"#).ok());

fn links(page: &str, text: &str) -> Vec<String> {
    let css = page.to_ascii_lowercase().ends_with(".css");
    let Some(re) = (if css { &*CSS } else { &*HTML }) else { return vec![] };
    let mut out = vec![];
    for c in re.captures_iter(text) {
        let whole = c.get(0).map_or("", |m| m.as_str());
        if !css && whole.len() == 5 && whole.eq_ignore_ascii_case("<base") {
            // Every link means something else then.
            return vec![];
        }
        let from_script = if css { None } else { SCRIPT.as_ref().and_then(|s| s.captures(whole)) };
        let c = from_script.as_ref().unwrap_or(&c);
        if let Some(m) = (1..c.len()).find_map(|i| c.get(i)) {
            out.push(m.as_str().trim().to_string());
        }
    }
    out
}

/// The path a link means, from the top of the folder; None if it leads elsewhere.
fn resolve(page: &str, link: &str) -> Option<String> {
    let clean = link.split(['?', '#']).next().unwrap_or("");
    if clean.is_empty() || clean.starts_with("//") || clean.contains(['{', '}', '$', '<', '\\', '*']) {
        return None;
    }
    // `http:`, `mailto:`, `data:`
    if clean.split('/').next().is_some_and(|s| s.contains(':')) {
        return None;
    }
    let clean = percent_encoding::percent_decode_str(clean).decode_utf8().ok()?.replace("&amp;", "&");
    let mut at: Vec<&str> = if clean.starts_with('/') { vec![] } else { page.split('/').collect() };
    at.pop();
    for part in clean.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                at.pop()?;
            }
            p => at.push(p),
        }
    }
    Some(at.join("/"))
}

/// `texts` are the pages that will be delivered, `root` the folder they go to.
pub fn check(rows: &[SyncRow], same: &[(String, String)], texts: &[(String, String)], exclude: &[String], root: &str, to_right: bool) -> Vec<Finding> {
    let comes = if to_right { Action::CopyRight } else { Action::CopyLeft };
    let mut out = vec![];
    for r in rows.iter().filter(|r| !r.dir && r.action == comes) {
        if let Some(why) = private(&r.path) {
            out.push(Finding::Private { path: r.path.clone(), why });
        }
        let (src, dst) = if to_right { (&r.left, &r.right) } else { (&r.right, &r.left) };
        let size = |e: &Option<super::remote::Entry>| e.as_ref().and_then(|e| e.size).unwrap_or(0);
        if src.is_some() && size(src) == 0 && size(dst) > 0 {
            out.push(Finding::Empty { path: r.path.clone() });
        }
    }
    let there = after(rows, same, root, to_right);
    let by_low: HashMap<String, &String> = there.iter().map(|p| (p.to_lowercase(), p)).collect();
    let mut seen = HashSet::new();
    for (page, text) in texts {
        for link in links(page, text) {
            let Some(p) = resolve(page, &link) else { continue };
            if p.is_empty() || there.contains(&p) || !seen.insert((page.clone(), p.clone())) {
                continue;
            }
            if let Some(real) = by_low.get(&p.to_lowercase()) {
                out.push(Finding::Case { path: page.clone(), link, real: (*real).clone() });
                continue;
            }
            // Only what is surely a file, and surely inside this folder. A link
            // from the top may mean a site this folder is only a part of.
            let file = p.rsplit('/').next().and_then(|n| n.rsplit_once('.')).is_some_and(|(n, e)| !n.is_empty() && (2..=5).contains(&e.len()) && e.chars().all(|c| c.is_ascii_alphanumeric()));
            let ends = p.match_indices('/').map(|(i, _)| i).chain([p.len()]).collect::<Vec<_>>();
            let left_out = ends.iter().any(|i| exclude.iter().any(|x| matches(x, &p[..*i])));
            if file && !link.starts_with('/') && !left_out {
                out.push(Finding::Missing { path: page.clone(), link });
            }
        }
    }
    out.truncate(MOST);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::remote::{Entry, EntryKind};

    fn row(p: &str, size: u64, old: Option<u64>, action: Action) -> SyncRow {
        let e = |n| Entry { size: Some(n), ..Entry::new(&format!("/{p}"), EntryKind::File) };
        SyncRow { path: p.into(), dir: false, left: Some(e(size)), right: old.map(e), action, reason: "", stranger: false, allowed: vec![] }
    }

    #[test]
    fn finds_what_breaks_only_when_live() {
        let rows = [
            row("index.html", 10, Some(9), Action::CopyRight),
            row("img/Logo.PNG", 10, None, Action::CopyRight),
            row("late.jpg", 10, None, Action::None),
            row("old.css", 10, Some(10), Action::DeleteRight),
            row(".env", 10, None, Action::CopyRight),
            row(".env.example", 10, None, Action::CopyRight),
            row("prices.csv", 0, Some(400), Action::CopyRight),
        ];
        let same = [("css/site.css".to_string(), "css/site.css".to_string())];
        let html = r##"<link href="css/site.css?v=2"><IMG src = 'img/logo.png'><img src="late.jpg"><link href="old.css">
            <!-- <img src="gone.png"> --><a href="https://x.org/a.png"><a href="mailto:a@b.co"><a href="#top"><a href="/shop/cart.html"><a href="about">
            <script>x.src = "made-up.png"; y = '<img src="no.png">'</script><script src="js/app.js"></script><img src="{{ hero }}.png"><a href="../up.html">
            <img src="node_modules/x/y.png"><img src="late.jpg"><a href="my%20file.pdf">"##;
        let f = check(&rows, &same, &[("index.html".into(), html.into())], &["node_modules".into()], "/", true);
        let case = Finding::Case { path: "index.html".into(), link: "img/logo.png".into(), real: "img/Logo.PNG".into() };
        assert!(f.contains(&case), "{f:?}");
        let missing: Vec<_> = f.iter().filter_map(|x| if let Finding::Missing { link, .. } = x { Some(link.as_str()) } else { None }).collect();
        assert_eq!(missing, ["late.jpg", "old.css", "js/app.js", "my%20file.pdf"]);
        assert_eq!(f.iter().filter(|x| std::matches!(x, Finding::Private { .. })).count(), 1);
        assert!(f.contains(&Finding::Empty { path: "prices.csv".into() }));
    }

    #[test]
    fn reads_style_sheets_and_leaves_odd_pages_alone() {
        let css = [("css/site.css".to_string(), "a{background:url(../img/a.png)} b{src:url('b.woff2')} /* url(c.png) */ i{background:url(data:image/png;base64,AA)}".to_string())];
        let rows = [row("css/site.css", 1, None, Action::CopyRight), row("img/a.png", 1, None, Action::CopyRight)];
        assert_eq!(check(&rows, &[], &css, &[], "/", true), [Finding::Missing { path: "css/site.css".into(), link: "b.woff2".into() }]);
        let based = [("index.html".to_string(), "<base href=\"/x/\"><img src=\"a.png\">".to_string())];
        assert!(check(&[], &[], &based, &[], "/", true).is_empty());
    }
}
