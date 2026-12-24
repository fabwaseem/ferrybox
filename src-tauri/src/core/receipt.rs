// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! A delivery written down as one page that opens in any browser and prints.
//! It loads nothing and holds no address, user name or password of the server.

use super::logbook::{Change, Trip, What};
use super::sitecheck::Look;
use chrono::{Local, TimeZone};
use std::fmt::Write;

/// Names of files and notes come from anywhere, so nothing goes in unescaped.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            // Characters that turn the reading direction could disguise a name.
            '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => {}
            c => out.push(c),
        }
    }
    out
}

fn time(ms: i64) -> String {
    Local.timestamp_millis_opt(ms).single().map_or_else(String::new, |t| t.format("%-d %B %Y, %H:%M (UTC%:z)").to_string())
}

fn size(n: u64) -> String {
    match n {
        0..=999 => format!("{n} B"),
        1000..=999_999 => format!("{:.1} KB", n as f64 / 1e3),
        _ => format!("{:.1} MB", n as f64 / 1e6),
    }
}

fn page(l: &Look) -> String {
    match &l.problem {
        Some(p) => p.clone(),
        None => format!("Answered well in {} ms", l.ms),
    }
}

const STYLE: &str = "body{font:15px/1.5 'Segoe UI',system-ui,sans-serif;color:#13262d;background:#fff;max-width:900px;margin:48px auto;padding:0 24px}h1{font-size:26px;line-height:1.2;margin:0 0 4px}p{margin:0 0 12px;max-width:70ch}dl{display:grid;grid-template-columns:max-content 1fr;gap:6px 24px;margin:24px 0;padding:16px 0;border:solid #b9c7cb;border-width:1px 0}dt{color:#48606a}dd{margin:0}table{width:100%;border-collapse:collapse;margin:8px 0 24px;font-size:13px}th{text-align:left;font-weight:600;border-bottom:2px solid #13262d}td,th{padding:5px 12px 5px 0;vertical-align:top}td{border-bottom:1px solid #dde5e7;overflow-wrap:anywhere}.n{text-align:right;white-space:nowrap}code{font:11px/1.6 Consolas,monospace;overflow-wrap:anywhere}small{color:#48606a}@media print{body{margin:0;max-width:none}tr{break-inside:avoid}}";

pub fn write(t: &Trip, changes: &[Change], site: &str, by: &str) -> String {
    let mut h = String::new();
    let row = |h: &mut String, k: &str, v: &str| {
        if !v.is_empty() {
            let _ = write!(h, "<dt>{k}</dt><dd>{}</dd>", esc(v));
        }
    };
    let title = format!("Delivery to {}", t.route.as_deref().unwrap_or(site));
    let _ = write!(
        h,
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\"><title>{0}</title><style>{STYLE}</style><h1>{0}</h1>",
        esc(&title)
    );
    let _ = write!(h, "<p>{}</p><dl>", esc(t.note.as_deref().unwrap_or_default()));
    row(&mut h, "Delivered by", by);
    row(&mut h, "Went live", &t.finished.map(time).unwrap_or_default());
    let list = [(t.replaced, "replaced"), (t.added, "added"), (t.deleted, "deleted")];
    row(&mut h, "Files", &list.iter().filter(|x| x.0 > 0).map(|(n, w)| format!("{n} {w}")).collect::<Vec<_>>().join(", "));
    if t.proven > 0 {
        row(&mut h, "Proof", &format!("{} read back from the server and found equal to the original", if t.proven == 1 { "1 file".into() } else { format!("{} files", t.proven) }));
    }
    row(&mut h, "Page checked", t.web.as_deref().unwrap_or_default());
    row(&mut h, "Before", &t.before.as_ref().map(page).unwrap_or_default());
    row(&mut h, "After", &t.after.as_ref().map(page).unwrap_or_default());
    if t.undone {
        row(&mut h, "Later", "This delivery was undone");
    }
    h.push_str("</dl><table><thead><tr><th>File</th><th>Change</th><th class=\"n\">Size</th><th>SHA-256 of the delivered file</th></tr></thead><tbody>");
    for c in changes {
        let (what, n) = match c.what {
            What::Add => ("Added", c.new_size),
            What::Replace => ("Replaced", c.new_size),
            What::Delete => ("Deleted", c.size),
            _ => continue,
        };
        let _ = write!(h, "<tr><td>{}</td><td>{what}</td><td class=\"n\">{}</td><td><code>{}</code></td></tr>", esc(&c.path), n.map(size).unwrap_or_default(), c.sha.as_deref().unwrap_or_default());
    }
    h.push_str("</tbody></table><p><small>To compare a file yourself, run <code>certutil -hashfile &quot;name of the file&quot; SHA256</code> on Windows, <code>shasum -a 256 &quot;name of the file&quot;</code> on macOS or <code>sha256sum &quot;name of the file&quot;</code> on Linux. This record was made by the sender with Ferrybox, not by an independent party.</small></p></html>");
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hostile_names_stay_text() {
        assert_eq!(esc("<img src=x onerror=\"a('b')\">&"), "&lt;img src=x onerror=&quot;a(&#39;b&#39;)&quot;&gt;&amp;");
        assert_eq!(esc("photo\u{202e}gpj.exe"), "photogpj.exe");
    }
}
