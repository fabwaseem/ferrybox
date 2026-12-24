// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Compare two folders and turn the differences into a plan. Nothing here
//! changes a file; the plan is shown first and then handed to the queue.

use super::engine::{ConflictRule, Target, same_content};
use super::logbook::Baseline;
use super::queue::Item;
use super::remote::{Entry, EntryKind, Fingerprint, Remote, path};
use super::sites::LOCAL;
use crate::error::{AppError, ErrorKind, Result};
use futures::StreamExt;
use futures::stream::FuturesUnordered;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Direction {
    ToRight,
    ToLeft,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum CompareBy {
    Time,
    Size,
    Content,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncOptions {
    pub direction: Direction,
    pub compare: CompareBy,
    /// Remove files on the receiving side that the other side does not have.
    pub delete: bool,
    /// `*.log`, `node_modules`, `cache/*.tmp`
    pub exclude: Vec<String>,
}

impl Default for SyncOptions {
    fn default() -> Self {
        Self { direction: Direction::ToRight, compare: CompareBy::Time, delete: false, exclude: vec![] }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Action {
    CopyRight,
    CopyLeft,
    DeleteRight,
    DeleteLeft,
    /// Needs a human.
    Conflict,
    None,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncRow {
    pub path: String,
    pub dir: bool,
    pub left: Option<Entry>,
    pub right: Option<Entry>,
    pub action: Action,
    pub reason: &'static str,
    /// Changed on the receiving side since the route last ran.
    pub stranger: bool,
    /// What the user may switch this row to.
    pub allowed: Vec<Action>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Plan {
    pub rows: Vec<SyncRow>,
    /// Files that already match and are left out of `rows`.
    pub same: usize,
    /// The equal files, for the memory of a route.
    #[serde(skip)]
    pub equal: Vec<(String, Fingerprint, Fingerprint)>,
    /// Their names on both sides, for the check before a delivery.
    #[serde(skip)]
    pub names: Vec<(String, String)>,
}

pub struct Side<'a> {
    pub remote: &'a dyn Remote,
    pub site: i64,
    pub root: String,
}

/// `*` matches within one name. A pattern without `/` matches at any depth.
pub fn matches(pattern: &str, rel: &str) -> bool {
    fn glob(p: &[char], s: &[char]) -> bool {
        match (p.first(), s.first()) {
            (None, None) => true,
            (Some('*'), _) => glob(&p[1..], s) || (s.first().is_some_and(|c| *c != '/') && glob(p, &s[1..])),
            (Some('?'), Some(c)) if *c != '/' => glob(&p[1..], &s[1..]),
            (Some(a), Some(b)) if a.eq_ignore_ascii_case(b) => glob(&p[1..], &s[1..]),
            _ => false,
        }
    }
    let p: Vec<char> = pattern.trim().trim_matches('/').chars().collect();
    let chars = |s: &str| s.chars().collect::<Vec<_>>();
    if p.is_empty() {
        return false;
    }
    if p.contains(&'/') { glob(&p, &chars(rel)) } else { glob(&p, &chars(path::name(rel))) }
}

type Tree = BTreeMap<String, Entry>;

/// Read a whole tree. One unreadable folder stops everything: treating it as
/// empty would make its files look deleted.
async fn walk(side: &Side<'_>, opts: &SyncOptions, stop: &CancellationToken, seen: &(dyn Fn(usize) + Send + Sync)) -> Result<Tree> {
    let mut out = Tree::new();
    match side.remote.stat(&side.root).await? {
        // A missing receiving folder is simply empty.
        None => return Ok(out),
        Some(e) if !e.is_dir_like() => return Err(AppError::invalid(format!("“{}” is not a folder.", side.root))),
        _ => {}
    }
    let mut todo = vec![side.root.clone()];
    let mut running = FuturesUnordered::new();
    loop {
        while running.len() < 4
            && let Some(dir) = todo.pop()
        {
            running.push(async move { side.remote.list(&dir).await });
        }
        let next = tokio::select! {
            () = stop.cancelled() => return Err(AppError::cancelled()),
            n = running.next() => n,
        };
        let Some(list) = next else { return Ok(out) };
        for e in list? {
            let Some(rel) = path::relative(&side.root, &e.path).map(str::to_string) else { continue };
            // Links to folders are not followed, and nothing of ours is synced.
            let skip = path::is_ours(&e.name)
                || (e.kind == EntryKind::Symlink && e.link_dir)
                || e.kind == EntryKind::Other
                || opts.exclude.iter().any(|p| matches(p, &rel));
            if skip {
                continue;
            }
            if e.kind == EntryKind::Dir {
                todo.push(e.path.clone());
            }
            out.insert(rel, e);
        }
        seen(out.len());
    }
}

/// The name both sides are matched by. A Windows disk ignores case and cannot
/// hold every name a server can.
pub(crate) fn key(rel: &str, windows: bool) -> String {
    if !windows {
        return rel.to_string();
    }
    rel.split('/').map(|s| path::safe_local_name(s).to_lowercase()).collect::<Vec<_>>().join("/")
}

pub async fn compare(
    left: &Side<'_>,
    right: &Side<'_>,
    opts: &SyncOptions,
    stop: &CancellationToken,
    seen: &(dyn Fn(usize) + Send + Sync),
) -> Result<Plan> {
    compare_since(left, right, opts, &Baseline::default(), stop, seen).await
}

/// Whether a file is still the one a route left there. Listings and single
/// questions can round times differently, hence the slack.
fn moved_on(then: Option<&Fingerprint>, now: &Entry, slack: i64) -> bool {
    let Some(then) = then else { return false };
    let now = now.fingerprint();
    if then.size != now.size {
        return true;
    }
    match (&then.etag, &now.etag, then.mtime, now.mtime) {
        (Some(a), Some(b), _, _) => a != b,
        (_, _, Some(a), Some(b)) => (a - b).abs() > slack.max(2000),
        _ => false,
    }
}

/// Like `compare`, but it also knows how a route left both sides last time.
pub async fn compare_since(
    left: &Side<'_>,
    right: &Side<'_>,
    opts: &SyncOptions,
    base: &Baseline,
    stop: &CancellationToken,
    seen: &(dyn Fn(usize) + Send + Sync),
) -> Result<Plan> {
    if left.site == right.site && (path::is_inside(&left.root, &right.root) || path::is_inside(&right.root, &left.root)) {
        return Err(AppError::invalid("These folders are inside each other, so they cannot be synced."));
    }
    let (from, name) = match opts.direction {
        Direction::ToRight => (Some(left), "left"),
        Direction::ToLeft => (Some(right), "right"),
        Direction::Both => (None, ""),
    };
    if let Some(s) = from
        && s.remote.stat(&s.root).await?.is_none()
    {
        // An unplugged drive or a mistyped path must never look like "delete all".
        return Err(AppError::new(ErrorKind::NotFound, format!("The {name} folder does not exist, so there is nothing to sync from.")));
    }
    let (a, b) = tokio::try_join!(walk(left, opts, stop, seen), walk(right, opts, stop, seen))?;
    let windows = crate::platform::FOLDS_CASE && (left.site == LOCAL || right.site == LOCAL);
    type Found = Vec<(String, Entry)>;
    let mut pairs: BTreeMap<String, (Found, Found)> = BTreeMap::new();
    for (rel, e) in a {
        pairs.entry(key(&rel, windows)).or_default().0.push((rel, e));
    }
    for (rel, e) in b {
        pairs.entry(key(&rel, windows)).or_default().1.push((rel, e));
    }

    let (cl, cr) = (left.remote.caps(), right.remote.caps());
    let slack = cl.mtime_slack_ms.max(cr.mtime_slack_ms).max(1000);
    let keeps_times = |to_right: bool| if to_right { cr.set_mtime } else { cl.set_mtime };
    let mut plan = Plan { rows: vec![], same: 0, equal: vec![], names: vec![] };
    for (k, (mut l, mut r)) in pairs {
        if stop.is_cancelled() {
            return Err(AppError::cancelled());
        }
        if l.len() > 1 || r.len() > 1 {
            for (rel, e, on_left) in l.into_iter().map(|(p, e)| (p, e, true)).chain(r.into_iter().map(|(p, e)| (p, e, false))) {
                let dir = e.kind == EntryKind::Dir;
                let (left, right) = if on_left { (Some(e), None) } else { (None, Some(e)) };
                let reason = "This computer would treat several of these names as the same file.";
                plan.rows.push(SyncRow { path: rel, dir, left, right, action: Action::Conflict, reason, stranger: false, allowed: vec![] });
            }
            continue;
        }
        let (l, r) = (l.pop(), r.pop());
        let rel = l.as_ref().or(r.as_ref()).map(|x| x.0.clone()).unwrap_or_default();
        let (l, r) = (l.map(|x| x.1), r.map(|x| x.1));
        let is_dir = |e: &Option<Entry>| e.as_ref().is_some_and(|e| e.kind == EntryKind::Dir);
        let dir = is_dir(&l) || is_dir(&r);
        let known = base.get(&k);
        let (l_moved, r_moved) = (
            l.as_ref().is_some_and(|e| moved_on(known.and_then(|b| b.0.as_ref()), e, slack)),
            r.as_ref().is_some_and(|e| moved_on(known.and_then(|b| b.1.as_ref()), e, slack)),
        );
        // Somebody else made or changed what a delete would remove.
        let foreign = |moved: bool| !base.is_empty() && !dir && (known.is_none() || moved);
        let mut stranger = false;
        let (action, reason, allowed) = match (&l, &r) {
            (Some(_), None) => match opts.direction {
                Direction::ToRight => (Action::CopyRight, "Only on the left.", vec![Action::CopyRight]),
                Direction::Both => (Action::CopyRight, "Only on the left.", vec![Action::CopyRight, Action::DeleteLeft]),
                Direction::ToLeft if opts.delete && foreign(l_moved) => {
                    stranger = true;
                    (Action::None, "New or changed on the left since last time.", vec![Action::DeleteLeft])
                }
                Direction::ToLeft if opts.delete => (Action::DeleteLeft, "Not on the right.", vec![Action::DeleteLeft]),
                Direction::ToLeft => (Action::None, "Only on the left.", vec![Action::DeleteLeft]),
            },
            (None, Some(_)) => match opts.direction {
                Direction::ToLeft => (Action::CopyLeft, "Only on the right.", vec![Action::CopyLeft]),
                Direction::Both => (Action::CopyLeft, "Only on the right.", vec![Action::CopyLeft, Action::DeleteRight]),
                Direction::ToRight if opts.delete && foreign(r_moved) => {
                    stranger = true;
                    (Action::None, "New or changed on the right since last time.", vec![Action::DeleteRight])
                }
                Direction::ToRight if opts.delete => (Action::DeleteRight, "Not on the left.", vec![Action::DeleteRight]),
                Direction::ToRight => (Action::None, "Only on the right.", vec![Action::DeleteRight]),
            },
            (Some(a), Some(b)) => {
                if is_dir(&l) != is_dir(&r) {
                    (Action::Conflict, "A file on one side, a folder on the other.", vec![])
                } else if dir {
                    plan.same += 1;
                    continue;
                } else {
                    let same_size = a.size == b.size;
                    let gap = match (a.mtime, b.mtime) {
                        (Some(x), Some(y)) => Some(x - y),
                        _ => None,
                    };
                    let same = same_size
                        && match opts.compare {
                            CompareBy::Size => true,
                            CompareBy::Content => {
                                same_content((left.remote, &a.path), (right.remote, &b.path), stop).await?
                            }
                            CompareBy::Time => match (gap, opts.direction) {
                                (None, _) => true,
                                (Some(g), _) if g.abs() <= slack => true,
                                // A server that stamps uploads itself shows a later date.
                                (Some(g), Direction::ToRight) => !keeps_times(true) && g < 0,
                                (Some(g), Direction::ToLeft) => !keeps_times(false) && g > 0,
                                (Some(_), Direction::Both) => !keeps_times(true) || !keeps_times(false),
                            },
                        };
                    if same {
                        let name = |side: &Side<'_>, e: &Entry| path::relative(&side.root, &e.path).unwrap_or_default().to_string();
                        plan.names.push((name(left, a), name(right, b)));
                        plan.equal.push((k, a.fingerprint(), b.fingerprint()));
                        plan.same += 1;
                        continue;
                    }
                    let both = vec![Action::CopyRight, Action::CopyLeft];
                    let left_newer = gap.is_some_and(|g| g > slack);
                    let right_newer = gap.is_some_and(|g| g < -slack);
                    match opts.direction {
                        Direction::ToRight if r_moved => {
                            stranger = true;
                            (Action::Conflict, "Changed on the right since last time.", both)
                        }
                        Direction::ToLeft if l_moved => {
                            stranger = true;
                            (Action::Conflict, "Changed on the left since last time.", both)
                        }
                        Direction::Both if l_moved && r_moved => {
                            stranger = true;
                            (Action::Conflict, "Changed on both sides since last time.", both)
                        }
                        Direction::ToRight => {
                            (Action::CopyRight, if right_newer { "Different. The right one is newer!" } else { "Different." }, both)
                        }
                        Direction::ToLeft => {
                            (Action::CopyLeft, if left_newer { "Different. The left one is newer!" } else { "Different." }, both)
                        }
                        Direction::Both if left_newer => (Action::CopyRight, "The left one is newer.", both),
                        Direction::Both if right_newer => (Action::CopyLeft, "The right one is newer.", both),
                        Direction::Both => (Action::Conflict, "Different, and neither is newer.", both),
                    }
                }
            }
            (None, None) => continue,
        };
        plan.rows.push(SyncRow { path: rel, dir, left: l, right: r, action, reason, stranger, allowed });
    }
    keep_folders_in_use(&mut plan.rows, base, windows);
    Ok(plan)
}

/// A folder is only deleted if everything in it is, and if a route has a memory,
/// only if something in it was there before.
fn keep_folders_in_use(rows: &mut [SyncRow], base: &Baseline, windows: bool) {
    let mut needed = std::collections::HashSet::new();
    for r in rows.iter().filter(|r| !matches!(r.action, Action::DeleteLeft | Action::DeleteRight)) {
        let mut p = r.path.as_str();
        while let Some((up, _)) = p.rsplit_once('/') {
            needed.insert(up.to_string());
            p = up;
        }
    }
    let mut ours = std::collections::HashSet::new();
    for k in base.keys() {
        let mut p = k.as_str();
        while let Some((up, _)) = p.rsplit_once('/') {
            ours.insert(up);
            p = up;
        }
    }
    for r in rows.iter_mut().filter(|r| r.dir && matches!(r.action, Action::DeleteLeft | Action::DeleteRight)) {
        if needed.contains(&r.path) {
            r.action = Action::None;
            r.reason = "Holds files that stay.";
        } else if !base.is_empty() && !ours.contains(key(&r.path, windows).as_str()) {
            r.action = Action::None;
            r.stranger = true;
            r.reason = "New since last time.";
        }
    }
}

pub struct Orders {
    pub to_right: Vec<Item>,
    pub to_left: Vec<Item>,
}

/// Turn the approved rows into jobs that carry what the preview showed.
pub fn orders(rows: &[SyncRow], left: (i64, &str), right: (i64, &str)) -> Orders {
    let mut out = Orders { to_right: vec![], to_left: vec![] };
    let place = |site: i64, root: &str, rel: &str| {
        let rel = if site == LOCAL { rel.split('/').map(path::safe_local_name).collect::<Vec<_>>().join("/") } else { rel.into() };
        path::join(root, &rel)
    };
    let expect = |e: &Option<Entry>| Some(e.as_ref().map_or(Target::Absent, |e| Target::Present(e.fingerprint())));
    let item = |kind, src: &Option<Entry>, dst: &Option<Entry>, dst_path: String| Item {
        kind,
        src_path: src.as_ref().map(|e| e.path.clone()).unwrap_or_default(),
        dst_path,
        size: src.as_ref().and_then(|e| e.size).unwrap_or(0),
        rule: ConflictRule::Ask,
        expect_source: src.as_ref().map(Entry::fingerprint),
        expect_target: expect(dst),
        storage_class: None,
        mode: None,
    };
    // Shared by both directions so neither can be forgotten.
    let copy = |r: &SyncRow, src: &Option<Entry>, dst: &Option<Entry>, site: i64, root: &str| {
        let to = dst.as_ref().map_or_else(|| place(site, root, &r.path), |e| e.path.clone());
        item(if r.dir { "mkdir" } else { "file" }, src, dst, to)
    };
    let remove = |e: &Option<Entry>| item("delete", &None, e, e.as_ref().map(|e| e.path.clone()).unwrap_or_default());
    for r in rows {
        match r.action {
            Action::CopyRight => out.to_right.push(copy(r, &r.left, &r.right, right.0, right.1)),
            Action::CopyLeft => out.to_left.push(copy(r, &r.right, &r.left, left.0, left.1)),
            _ => {}
        }
    }
    // Deepest first, so folders are empty when their turn comes.
    for r in rows.iter().rev() {
        match r.action {
            Action::DeleteRight if r.right.is_some() => out.to_right.push(remove(&r.right)),
            Action::DeleteLeft if r.left.is_some() => out.to_left.push(remove(&r.left)),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::remote::local::{LocalRemote, from_native};
    use std::time::{Duration, SystemTime};

    #[test]
    fn exclude_patterns() {
        assert!(matches("node_modules", "a/node_modules"));
        assert!(matches("*.LOG", "deep/x.log"));
        assert!(!matches("*.log", "deep/x.log.txt"));
        assert!(matches("cache/*.tmp", "cache/a.tmp"));
        assert!(!matches("cache/*.tmp", "cache/sub/a.tmp"));
        assert!(!matches("", "a"));
    }

    #[test]
    fn hostile_names_stay_inside_the_folder() {
        let e = Entry::new("/srv/x", crate::core::remote::EntryKind::File);
        let row = |p: &str| SyncRow { path: p.into(), dir: false, left: None, right: Some(e.clone()), action: Action::CopyLeft, reason: "", stranger: false, allowed: vec![] };
        for p in ["..\\..\\evil.exe", "../../evil.exe", "a/../../b", "C:\\Windows\\x", "CON", "a:b"] {
            let to = &orders(&[row(p)], (LOCAL, "/site"), (1, "/srv")).to_left[0].dst_path;
            let rest = to.strip_prefix("/site/").unwrap();
            assert!(rest.split('/').all(|x| x != ".."), "{to}");
            assert!(!cfg!(windows) || !rest.contains(['\\', ':']) && rest.split('/').all(|x| x != "CON"), "{to}");
        }
    }

    fn put(p: &std::path::Path, text: &str, age: u64) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
        let f = std::fs::OpenOptions::new().write(true).open(p).unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(age)).unwrap();
    }

    async fn plan(a: &std::path::Path, b: &std::path::Path, direction: Direction, compare_by: CompareBy, delete: bool) -> Result<Plan> {
        let (l, r) = (LocalRemote, LocalRemote);
        let left = Side { remote: &l, site: 0, root: from_native(a).unwrap() };
        let right = Side { remote: &r, site: 0, root: from_native(b).unwrap() };
        let o = SyncOptions { direction, compare: compare_by, delete, exclude: vec!["*.tmp".into()] };
        compare(&left, &right, &o, &CancellationToken::new(), &|_| {}).await
    }
    fn short(p: &Plan) -> Vec<(String, Action)> {
        p.rows.iter().map(|r| (r.path.clone(), r.action)).collect()
    }

    #[tokio::test]
    async fn plans_every_kind_of_difference() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        put(&a.join("same"), "x", 500);
        put(&b.join("same"), "x", 500);
        put(&a.join("newer-left"), "new", 10);
        put(&b.join("newer-left"), "old!", 900);
        put(&a.join("newer-right"), "old!", 900);
        put(&b.join("newer-right"), "new", 10);
        put(&a.join("d/only-left"), "x", 5);
        put(&b.join("e/only-right"), "x", 5);
        put(&a.join("junk.tmp"), "x", 5);
        put(&a.join("thing"), "x", 5);
        put(&b.join("thing/inside"), "x", 5);
        use Action::*;
        let p = plan(&a, &b, Direction::ToRight, CompareBy::Time, true).await.unwrap();
        let get = |p: &Plan, n: &str| short(p).into_iter().find(|r| r.0 == n).map(|r| r.1);
        assert_eq!(get(&p, "newer-left"), Some(CopyRight));
        assert_eq!(get(&p, "newer-right"), Some(CopyRight));
        assert!(p.rows.iter().find(|r| r.path == "newer-right").unwrap().reason.contains("newer!"));
        assert_eq!(get(&p, "d/only-left"), Some(CopyRight));
        assert_eq!(get(&p, "e/only-right"), Some(DeleteRight));
        assert_eq!(get(&p, "e"), Some(DeleteRight));
        assert_eq!(get(&p, "thing"), Some(Conflict));
        assert_eq!((get(&p, "same"), get(&p, "junk.tmp")), (Option::None, Option::None));

        let p = plan(&a, &b, Direction::ToRight, CompareBy::Time, false).await.unwrap();
        assert_eq!(get(&p, "e/only-right"), Some(None));
        let p = plan(&a, &b, Direction::Both, CompareBy::Time, true).await.unwrap();
        assert_eq!(get(&p, "newer-right"), Some(CopyLeft));
        assert_eq!(get(&p, "e/only-right"), Some(CopyLeft));

        // Folders are removed after what is in them.
        let p = plan(&a, &b, Direction::ToRight, CompareBy::Time, true).await.unwrap();
        let o = orders(&p.rows, (0, "C:/a"), (0, "C:/b"));
        let del: Vec<_> = o.to_right.iter().filter(|i| i.kind == "delete").map(|i| path::name(&i.dst_path).to_string()).collect();
        let at = |n: &str| del.iter().position(|d| d == n).unwrap();
        assert!(at("only-right") < at("e"));
        assert!(o.to_left.is_empty());
    }

    #[tokio::test]
    async fn content_beats_dates_and_a_missing_source_is_an_error() {
        let t = tempfile::tempdir().unwrap();
        let (a, b) = (t.path().join("a"), t.path().join("b"));
        put(&a.join("f"), "abc", 5);
        put(&b.join("f"), "abd", 5);
        put(&a.join("g"), "abc", 5);
        put(&b.join("g"), "abc", 5000);
        assert!(plan(&a, &b, Direction::ToRight, CompareBy::Size, false).await.unwrap().rows.is_empty());
        let p = plan(&a, &b, Direction::ToRight, CompareBy::Content, false).await.unwrap();
        assert_eq!(short(&p), [("f".into(), Action::CopyRight)]);
        let e = plan(&t.path().join("gone"), &b, Direction::ToRight, CompareBy::Time, true).await.unwrap_err();
        assert_eq!(e.kind, ErrorKind::NotFound);
        assert!(plan(&a, &a.join("x"), Direction::ToRight, CompareBy::Time, true).await.is_err());
    }
}
