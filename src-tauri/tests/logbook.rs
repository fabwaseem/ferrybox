// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Undo and saved routes, against real protocol servers in this process.

mod support;

use ferrybox_lib::core::engine::ConflictRule;
use ferrybox_lib::core::logbook::{DAY, Delivery, Leg, Logbook, Route, Routes, Rules, Standing, Voyage, What};
use ferrybox_lib::core::queue::{Item, Queue};
use ferrybox_lib::core::remote::local::{LocalRemote, from_native};
use ferrybox_lib::core::sites::{Connector, Hub, LOCAL, Protocol, Secrets, SiteConfig};
use ferrybox_lib::core::sync::{Action, Direction, Plan, Side, SyncOptions, compare_since, orders};
use ferrybox_lib::db::{Db, now_ms};
use ferrybox_lib::error::Result;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use support::*;
use tokio_util::sync::CancellationToken;

struct Fixed;
impl Secrets for Fixed {
    fn get(&self, _: i64) -> Result<Option<String>> {
        Ok(Some(PASSWORD.into()))
    }
    fn set(&self, _: i64, _: &str) -> Result<()> {
        Ok(())
    }
    fn delete(&self, _: i64) -> Result<()> {
        Ok(())
    }
}
struct Keys3;
impl Secrets for Keys3 {
    fn get(&self, _: i64) -> Result<Option<String>> {
        Ok(Some(SECRET_KEY.into()))
    }
    fn set(&self, _: i64, _: &str) -> Result<()> {
        Ok(())
    }
    fn delete(&self, _: i64) -> Result<()> {
        Ok(())
    }
}

struct Yard {
    _tmp: tempfile::TempDir,
    here: PathBuf,
    there: PathBuf,
    kept: PathBuf,
    _server: Server,
    hub: Arc<Hub>,
    db: Db,
    log: Arc<Logbook>,
    q: Arc<Queue>,
    site: i64,
    stages: bool,
}

const RULES: Rules = Rules { keep: true, days: 30, largest: 1_000_000 };

async fn yard(p: Protocol) -> Yard {
    let tmp = scratch(env!("CARGO_TARGET_TMPDIR"));
    let (here, base, kept) = (tmp.path().join("here"), tmp.path().join("there"), tmp.path().join("kept"));
    std::fs::create_dir_all(&here).unwrap();
    let there = if p == Protocol::S3 { base.join("cargo") } else { base.clone() };
    std::fs::create_dir_all(&there).unwrap();
    let mut c = SiteConfig { protocol: p, host: "127.0.0.1".into(), user: USER.into(), ..Default::default() };
    let server = match p {
        Protocol::Sftp => sftp(&there, 0, SftpOptions::default()).await,
        Protocol::S3 => s3(&base, 0).await,
        _ => webdav(&there, 0).await,
    };
    c.port = server.port;
    let mut secrets: Arc<dyn Secrets> = Arc::new(Fixed);
    if p == Protocol::S3 {
        c = SiteConfig { host: format!("http://127.0.0.1:{}", server.port), user: ACCESS_KEY.into(), bucket: "cargo".into(), region: "us-east-1".into(), path_style: true, ..c };
        secrets = Arc::new(Keys3);
    } else if p == Protocol::Webdav {
        c.host = format!("http://127.0.0.1:{}", server.port);
    }
    let db = Db::open(&tmp.path().join("ferry.db")).unwrap();
    let hub = Arc::new(Hub::new(db.clone(), secrets));
    let site = hub.save(None, "Pier", c, Some(PASSWORD.into())).unwrap().id;
    if p == Protocol::Sftp {
        let fp = hub.get(site).await.err().unwrap().data.unwrap()["fingerprint"].as_str().unwrap().to_string();
        hub.trust.accept("127.0.0.1", server.port, &fp).unwrap();
    }
    hub.get(site).await.unwrap();
    let log = Logbook::new(db.clone(), kept.clone(), RULES).unwrap();
    let q = Queue::new(db.clone(), hub.clone(), false).unwrap();
    q.log_to(log.clone());
    tokio::spawn(q.clone().run());
    Yard { _tmp: tmp, here, there, kept, _server: server, hub, db, log, q, site, stages: p != Protocol::S3 }
}

fn put(dir: &Path, name: &str, text: &str) {
    let p = dir.join(name);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}
fn text(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name)).ok()
}

impl Yard {
    async fn idle(&self) {
        for _ in 0..1500 {
            let c = self.q.counts().unwrap();
            if c.queued + c.running == 0 {
                assert_eq!(c.failed, 0, "{:#?}", self.q.page("problems", 0, 5).unwrap());
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("{:#?}", self.q.page("active", 0, 5).unwrap());
    }
    async fn plan(&self, route: Option<i64>, o: &SyncOptions) -> Plan {
        let there = self.hub.get(self.site).await.unwrap();
        let l = Side { remote: &LocalRemote, site: LOCAL, root: from_native(&self.here).unwrap() };
        let r = Side { remote: &*there, site: self.site, root: "/".into() };
        let base = route.map(|r| Routes(self.db.clone()).baseline(r).unwrap()).unwrap_or_default();
        let p = compare_since(&l, &r, o, &base, &CancellationToken::new(), &|_| {}).await.unwrap();
        if let Some(r) = route {
            Routes(self.db.clone()).seen_equal(r, &p.equal).unwrap();
        }
        p
    }
    /// Compare, apply everything, and return the entry in the logbook.
    async fn publish(&self, route: Option<i64>, o: &SyncOptions) -> String {
        let p = self.plan(route, o).await;
        let root = from_native(&self.here).unwrap();
        let items = orders(&p.rows, (LOCAL, &root), (self.site, "/")).to_right;
        let leg = |route| Leg { route, to_right: true, src_root: root.clone(), dst_root: "/".into(), windows: true };
        let trip = self.q.add_as(LOCAL, self.site, &items, &Voyage { route: route.map(leg), ..Voyage::new("sync") }).unwrap();
        self.idle().await;
        trip
    }
    async fn undo(&self, trip: &str) -> (Vec<(String, Standing)>, String) {
        let remote = self.hub.get(self.site).await.unwrap();
        let rows = self.log.check(trip, &*remote, &CancellationToken::new()).await.unwrap();
        let picked: Vec<i64> = rows.iter().filter(|r| r.standing == Standing::Ready).map(|r| r.change.id).collect();
        let items = self.log.undo(&rows, &picked).unwrap();
        let v = Voyage { undoes: Some(trip.into()), ..Voyage::new("undo") };
        let id = self.q.add_as(LOCAL, self.site, &items, &v).unwrap();
        self.idle().await;
        (rows.into_iter().map(|r| (r.change.path, r.standing)).collect(), id)
    }
}

fn mirror() -> SyncOptions {
    SyncOptions { delete: true, ..Default::default() }
}

async fn a_publish_can_be_undone_and_redone(p: Protocol) {
    let y = yard(p).await;
    put(&y.there, "index.html", "old page");
    put(&y.there, "gone/deep/note.txt", "only on the server");
    put(&y.here, "index.html", "new page, longer");
    put(&y.here, "blog/first.html", "hello");
    let trip = y.publish(None, &mirror()).await;
    assert_eq!(text(&y.there, "index.html").unwrap(), "new page, longer");
    assert_eq!(text(&y.there, "blog/first.html").unwrap(), "hello");
    assert!(text(&y.there, "gone/deep/note.txt").is_none());
    let t = &y.log.trips(0, 10).unwrap()[0];
    assert_eq!((t.added, t.replaced, t.deleted, t.not_kept, t.undone), (1, 1, 1, 0, false), "{t:?}");

    let (rows, back) = y.undo(&trip).await;
    assert!(rows.iter().all(|r| r.1 == Standing::Ready), "{rows:?}");
    assert_eq!(text(&y.there, "index.html").unwrap(), "old page");
    assert_eq!(text(&y.there, "gone/deep/note.txt").unwrap(), "only on the server");
    assert!(!y.there.join("blog/first.html").exists());
    if p != Protocol::S3 {
        assert!(!y.there.join("blog").exists(), "new folders go too");
    }
    assert!(y.log.trips(0, 10).unwrap().iter().any(|t| t.id == trip && t.undone));

    // An undo is a trip like any other.
    y.undo(&back).await;
    assert_eq!(text(&y.there, "index.html").unwrap(), "new page, longer");
    assert_eq!(text(&y.there, "blog/first.html").unwrap(), "hello");
    assert!(text(&y.there, "gone/deep/note.txt").is_none());
}
#[tokio::test(flavor = "multi_thread")]
async fn undo_over_sftp() {
    a_publish_can_be_undone_and_redone(Protocol::Sftp).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn undo_over_s3() {
    a_publish_can_be_undone_and_redone(Protocol::S3).await;
}
#[tokio::test(flavor = "multi_thread")]
async fn undo_over_webdav() {
    a_publish_can_be_undone_and_redone(Protocol::Webdav).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn undo_leaves_later_work_alone() {
    let y = yard(Protocol::Sftp).await;
    put(&y.there, "a.txt", "old a");
    put(&y.there, "b.txt", "old b");
    put(&y.here, "a.txt", "new a!");
    put(&y.here, "b.txt", "new b!");
    let trip = y.publish(None, &mirror()).await;
    put(&y.there, "a.txt", "somebody's fix");
    let (rows, _) = y.undo(&trip).await;
    assert_eq!(rows.iter().map(|r| r.1).collect::<Vec<_>>(), [Standing::Changed, Standing::Ready]);
    assert_eq!(text(&y.there, "a.txt").unwrap(), "somebody's fix");
    assert_eq!(text(&y.there, "b.txt").unwrap(), "old b");
}

#[tokio::test(flavor = "multi_thread")]
async fn what_is_not_kept_is_said_and_old_versions_go_on_their_date() {
    let y = yard(Protocol::Sftp).await;
    put(&y.there, "film.bin", &"x".repeat(1_000_001));
    put(&y.there, "small.txt", "old");
    put(&y.here, "film.bin", "new film");
    put(&y.here, "small.txt", "newer");
    let trip = y.publish(None, &mirror()).await;
    let c = y.log.changes(&trip).unwrap();
    assert_eq!((c[0].what, c[0].kept, c[1].kept), (What::Replace, false, true));
    assert!(c[0].why.as_ref().unwrap().contains("larger than"));
    assert_eq!(y.log.trips(0, 1).unwrap()[0].not_kept, 1);
    assert_eq!(y.undo(&trip).await.0[0].1, Standing::NotKept);
    assert_eq!(y.log.size().unwrap(), 3 + 5);

    y.log.tidy(now_ms() + 29 * DAY).unwrap();
    assert_eq!(y.log.trips(0, 9).unwrap().len(), 2);
    y.log.tidy(now_ms() + 31 * DAY).unwrap();
    assert!(y.log.trips(0, 9).unwrap().is_empty());
    assert_eq!(std::fs::read_dir(&y.kept).unwrap().count(), 0);
}

/// A skipped or cancelled transfer changed nothing, so there is nothing to undo.
#[tokio::test(flavor = "multi_thread")]
async fn only_real_changes_are_written_down() {
    let y = yard(Protocol::Sftp).await;
    put(&y.there, "a.txt", "old");
    put(&y.here, "a.txt", "newer");
    let item = |rule| Item {
        kind: "file",
        src_path: from_native(&y.here.join("a.txt")).unwrap(),
        dst_path: "/a.txt".into(),
        size: 5,
        rule,
        expect_source: None,
        expect_target: None,
        storage_class: None,
        mode: None,
    };
    y.q.add(LOCAL, y.site, &[item(ConflictRule::Skip)]).unwrap();
    y.q.add(LOCAL, y.site, &[item(ConflictRule::Ask)]).unwrap();
    y.idle().await;
    assert!(y.log.trips(0, 9).unwrap().is_empty());
    let id = y.q.page("problems", 0, 9).unwrap()[0].id;
    y.q.decide(id, ConflictRule::Overwrite, false).unwrap();
    y.idle().await;
    assert_eq!(y.log.trips(0, 9).unwrap()[0].replaced, 1);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_route_notices_what_others_changed() {
    let y = yard(Protocol::Sftp).await;
    for n in ["index.html", "about.html", "style.css"] {
        put(&y.here, n, "first version");
    }
    let r = Route { id: 0, name: "Bakery".into(), left_site: LOCAL, left: from_native(&y.here).unwrap(), right_site: y.site, right: "/".into(), options: mirror(), web: None, last_run: None };
    let route = Routes(y.db.clone()).save(&r).unwrap();
    y.publish(Some(route), &mirror()).await;
    let p = y.plan(Some(route), &mirror()).await;
    assert_eq!((p.rows.len(), p.same), (0, 3));

    // The client edits one page on the server and uploads a picture. I change two pages.
    put(&y.there, "about.html", "the client's new opening hours");
    put(&y.there, "uploads/oven.jpg", "picture");
    put(&y.here, "about.html", "my second version");
    put(&y.here, "index.html", "my second version");
    let p = y.plan(Some(route), &mirror()).await;
    let row = |n: &str| p.rows.iter().find(|r| r.path == n).unwrap();
    assert_eq!((row("about.html").action, row("about.html").stranger), (Action::Conflict, true));
    assert_eq!((row("index.html").action, row("index.html").stranger), (Action::CopyRight, false));
    assert_eq!((row("uploads/oven.jpg").action, row("uploads/oven.jpg").stranger), (Action::None, true));
    assert_eq!((row("uploads").action, row("uploads").stranger), (Action::None, false), "the folder stays with its file");
    std::fs::create_dir(y.there.join("empty")).unwrap();
    let e = y.plan(Some(route), &mirror()).await;
    assert_eq!(e.rows.iter().find(|r| r.path == "empty").unwrap().action, Action::None);
    std::fs::remove_dir(y.there.join("empty")).unwrap();
    // Without the memory of a route both would be lost.
    let blind = y.plan(None, &mirror()).await;
    let blind = |n: &str| blind.rows.iter().find(|r| r.path == n).unwrap().action;
    assert_eq!((blind("about.html"), blind("uploads/oven.jpg")), (Action::CopyRight, Action::DeleteRight));

    // Deleting what I published myself still works.
    std::fs::remove_file(y.here.join("style.css")).unwrap();
    y.publish(Some(route), &mirror()).await;
    assert!(!y.there.join("style.css").exists());
    assert_eq!(text(&y.there, "about.html").unwrap(), "the client's new opening hours");
    assert!(y.there.join("uploads/oven.jpg").exists());

    // Taking my own work back is not the work of somebody else.
    put(&y.here, "index.html", "my third version, with a mistake");
    let trip = y.publish(Some(route), &mirror()).await;
    let (_, back) = y.undo(&trip).await;
    assert!(!back.is_empty());
    let p = y.plan(Some(route), &mirror()).await;
    let r = p.rows.iter().find(|r| r.path == "index.html").unwrap();
    assert_eq!((r.action, r.stranger), (Action::CopyRight, false));

    // Both ways, a change on both sides is a question.
    let both = SyncOptions { direction: Direction::Both, ..Default::default() };
    let p = y.plan(Some(route), &both).await;
    assert_eq!(p.rows.iter().find(|r| r.path == "about.html").unwrap().action, Action::Conflict);
}

// ---- deliveries

impl Yard {
    fn send(&self, names: &[&str]) -> String {
        let root = from_native(&self.here).unwrap();
        let items: Vec<Item> = names
            .iter()
            .map(|n| Item {
                kind: "file",
                src_path: format!("{root}/{n}"),
                dst_path: format!("/{n}"),
                size: 0,
                rule: ConflictRule::Overwrite,
                expect_source: None,
                expect_target: std::fs::metadata(self.there.join(n)).is_err().then_some(ferrybox_lib::core::engine::Target::Absent),
                storage_class: None,
                mode: None,
            })
            .collect();
        self.deliver(items)
    }
    fn deliver(&self, items: Vec<Item>) -> String {
        let delivery = Some(Delivery { stages: self.stages, note: Some("Spring menu".into()), web: None });
        self.q.add_as(LOCAL, self.site, &items, &Voyage { delivery, ..Voyage::new("sync") }).unwrap()
    }
    async fn until(&self, what: &str, done: impl Fn(&Self) -> bool) {
        for _ in 0..1000 {
            if done(self) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("never: {what}. {:#?} {:#?}", self.q.tick().unwrap(), self.q.page("all", 0, 9).unwrap());
    }
    fn stage(&self, trip: &str) -> String {
        self.log.trip(trip).unwrap().stage.unwrap()
    }
    fn litter(&self) -> Vec<String> {
        walk(&self.there).into_iter().filter(|n| n.contains("ferrypart") || n.contains("ferryback")).collect()
    }
    fn retry(&self) {
        self.q.resume(&self.q.ids(&["failed".into()]).unwrap()).unwrap();
    }
}
fn walk(d: &Path) -> Vec<String> {
    let mut out = vec![];
    for e in std::fs::read_dir(d).unwrap().flatten() {
        if e.path().is_dir() {
            out.extend(walk(&e.path()));
        }
        out.push(e.path().to_string_lossy().into_owned());
    }
    out
}

#[tokio::test(flavor = "multi_thread")]
async fn nothing_is_visible_until_all_of_it_can_be() {
    let y = yard(Protocol::Sftp).await;
    put(&y.there, "index.html", "old page");
    put(&y.here, "index.html", "new page, longer");
    put(&y.here, "img/oven.svg", "<svg/>");
    // One file cannot be read, so the delivery cannot be complete.
    let trip = y.send(&["index.html", "img/oven.svg", "style.css"]);
    y.until("one fails", |y| y.q.counts().unwrap().failed == 1 && y.q.counts().unwrap().ready == 2).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(text(&y.there, "index.html").unwrap(), "old page");
    assert!(!y.there.join("img/oven.svg").exists());
    assert_eq!(y.stage(&trip), "loading");

    put(&y.here, "style.css", "body{}");
    y.retry();
    y.until("done", |y| y.stage(&trip) == "done").await;
    assert_eq!(text(&y.there, "index.html").unwrap(), "new page, longer");
    assert_eq!(text(&y.there, "img/oven.svg").unwrap(), "<svg/>");
    assert_eq!(y.litter(), Vec::<String>::new());
    let t = y.log.trip(&trip).unwrap();
    assert_eq!((t.proven, t.replaced, t.added, t.note.as_deref()), (3, 1, 2, Some("Spring menu")));
    let c = y.log.changes(&trip).unwrap();
    let sha = c.iter().find(|c| c.path == "/index.html").unwrap().sha.clone().unwrap();
    // echo -n "new page, longer" | sha256sum
    use sha2::{Digest, Sha256};
    assert_eq!(sha, hex::encode(Sha256::digest(b"new page, longer")));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_change_by_somebody_else_stops_the_whole_delivery() {
    for (rule, expect) in [(ConflictRule::Skip, "the client was here"), (ConflictRule::Overwrite, "my new page")] {
        let y = yard(Protocol::Sftp).await;
        put(&y.there, "index.html", "old page");
        put(&y.here, "index.html", "my new page");
        let p = y.plan(None, &SyncOptions::default()).await;
        let mut items = orders(&p.rows, (LOCAL, &from_native(&y.here).unwrap()), (y.site, "/")).to_right;
        let mut late = items[0].clone();
        late.src_path = late.src_path.replace("index.html", "a.css");
        late.dst_path = "/a.css".into();
        late.expect_source = None;
        late.expect_target = Some(ferrybox_lib::core::engine::Target::Absent);
        items.push(late);
        let trip = y.deliver(items);
        y.until("page waits", |y| y.q.counts().unwrap().ready == 1 && y.q.counts().unwrap().failed == 1).await;
        put(&y.there, "index.html", "the client was here");
        put(&y.here, "a.css", "a{}");
        y.retry();
        y.until("asks", |y| y.q.counts().unwrap().conflict == 1).await;
        assert!(!y.there.join("a.css").exists(), "nothing else may go live");
        let id = y.q.ids(&["conflict".into()]).unwrap()[0];
        y.q.decide(id, rule, false).unwrap();
        y.until("done", |y| y.stage(&trip) == "done").await;
        assert_eq!(text(&y.there, "index.html").unwrap(), expect);
        assert_eq!(text(&y.there, "a.css").unwrap(), "a{}");
        assert_eq!(y.litter(), Vec::<String>::new());
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn calling_a_delivery_off_leaves_no_trace() {
    let y = yard(Protocol::Sftp).await;
    put(&y.there, "index.html", "old page");
    put(&y.here, "index.html", "new page, longer");
    put(&y.here, "blog/deep/a.html", "a");
    let p = y.plan(None, &SyncOptions::default()).await;
    let mut items = orders(&p.rows, (LOCAL, &from_native(&y.here).unwrap()), (y.site, "/")).to_right;
    let mut missing = items.last().unwrap().clone();
    missing.src_path += ".gone";
    missing.dst_path += ".gone";
    missing.expect_source = None;
    items.push(missing);
    let trip = y.deliver(items);
    y.until("one fails", |y| y.q.counts().unwrap().failed == 1 && y.q.counts().unwrap().ready == 2).await;
    // Cancelling any part calls all of it off.
    y.q.cancel(&y.q.ids(&["failed".into()]).unwrap()).await.unwrap();
    assert_eq!(y.stage(&trip), "off");
    assert_eq!(text(&y.there, "index.html").unwrap(), "old page");
    assert_eq!(walk(&y.there).len(), 1, "{:?}", walk(&y.there));
}

/// Closing the program at any moment, again and again, never mixes old and new
/// before the switch, and always ends with all of it.
#[tokio::test(flavor = "multi_thread")]
async fn a_delivery_survives_being_closed_at_any_moment() {
    let mut y = yard(Protocol::Sftp).await;
    let names: Vec<String> = (0..30).map(|n| format!("p{n}/page{n}.html")).collect();
    for n in &names {
        put(&y.there, n, "old");
        put(&y.here, n, &format!("new content of {n}"));
    }
    let trip = y.send(&names.iter().map(String::as_str).collect::<Vec<_>>());
    let mut stops = 0;
    for round in 0..400u64 {
        tokio::time::sleep(Duration::from_millis(15 + round * 7 % 45)).await;
        if y.stage(&trip) == "done" {
            break;
        }
        y.q.close(Duration::from_secs(5)).await;
        let new = names.iter().filter(|n| text(&y.there, n).as_deref() != Some("old")).count();
        assert!(y.stage(&trip) != "loading" || new == 0, "{new} files were visible too early");
        stops += 1;
        // Held, as after a restart. Only the switch goes on by itself.
        let q = Queue::new(y.db.clone(), y.hub.clone(), false).unwrap();
        q.log_to(y.log.clone());
        tokio::spawn(q.clone().run());
        q.hold(round % 3 == 0 && y.stage(&trip) == "switching");
        y.q = q;
    }
    y.until("done", |y| y.stage(&trip) == "done").await;
    for n in &names {
        assert_eq!(text(&y.there, n).unwrap(), format!("new content of {n}"));
    }
    assert_eq!(y.litter(), Vec::<String>::new());
    assert_eq!(y.log.trip(&trip).unwrap().replaced, 30);
    assert!(stops > 2, "only stopped {stops} times");
}

#[tokio::test(flavor = "multi_thread")]
async fn on_s3_pages_go_last() {
    let y = yard(Protocol::S3).await;
    put(&y.there, "index.html", "old page");
    put(&y.here, "index.html", "new page that needs new.css");
    let trip = y.send(&["index.html", "new.css"]);
    y.until("the style fails", |y| y.q.counts().unwrap().failed == 1).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(text(&y.there, "index.html").unwrap(), "old page");
    put(&y.here, "new.css", "b{}");
    y.retry();
    y.until("done", |y| y.stage(&trip) == "done").await;
    assert_eq!(text(&y.there, "index.html").unwrap(), "new page that needs new.css");
    assert_eq!(y.log.trip(&trip).unwrap().proven, 2);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_record_outlives_the_old_versions() {
    let y = yard(Protocol::Sftp).await;
    put(&y.there, "index.html", "old page");
    put(&y.here, "index.html", "new page, longer");
    let trip = y.send(&["index.html"]);
    y.until("asks or done", |y| y.stage(&trip) == "done" || y.q.counts().unwrap().conflict == 1).await;
    if let Some(id) = y.q.ids(&["conflict".into()]).unwrap().first() {
        y.q.decide(*id, ConflictRule::Overwrite, false).unwrap();
        y.until("done", |y| y.stage(&trip) == "done").await;
    }
    y.log.tidy(now_ms() + 31 * DAY).unwrap();
    let c = y.log.changes(&trip).unwrap();
    assert!(c[0].sha.is_some() && !c[0].kept);
    assert_eq!(walk(&y.kept).iter().filter(|p| Path::new(p).is_file()).count(), 0);
    let remote = y.hub.get(y.site).await.unwrap();
    let rows = y.log.check(&trip, &*remote, &CancellationToken::new()).await.unwrap();
    assert!(rows.iter().all(|r| r.standing == Standing::NotKept));
    y.log.tidy(now_ms() + 400 * DAY).unwrap();
    assert!(y.log.trip(&trip).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn large_files_are_read_back_without_a_stall() {
    let y = yard(Protocol::Sftp).await;
    std::fs::write(y.here.join("film.mp4"), noise(26_000_000, 1)).unwrap();
    std::fs::write(y.here.join("list.pdf"), noise(9_000_000, 2)).unwrap();
    let names: Vec<String> = (0..8).map(|n| format!("p{n}.html")).collect();
    for n in &names {
        put(&y.here, n, "page");
    }
    let mut all: Vec<&str> = names.iter().map(String::as_str).collect();
    all.extend(["film.mp4", "list.pdf"]);
    let began = std::time::Instant::now();
    let trip = y.send(&all);
    y.until("done", |y| y.stage(&trip) == "done").await;
    println!("35 MB delivered and read back in {:?}", began.elapsed());
    assert_eq!(y.log.trip(&trip).unwrap().proven, 10);
}

/// A server decides its own file names. None of them may reach the place where
/// old versions are kept, or anything else on this PC.
#[tokio::test(flavor = "multi_thread")]
async fn names_from_a_server_do_not_steer_where_old_versions_go() {
    let y = yard(Protocol::Sftp).await;
    for n in ["CON", "a..b", "..%2f..%2fout.txt", "$(calc).txt", "' OR 1=1 --.txt"] {
        put(&y.there, n, "from the server");
    }
    let p = y.plan(None, &mirror()).await;
    let items = orders(&p.rows, (LOCAL, &from_native(&y.here).unwrap()), (y.site, "/")).to_right;
    let trip = y.deliver(items);
    y.until("done", |y| y.stage(&trip) == "done").await;
    let kept: Vec<_> = walk(&y.kept).into_iter().filter(|p| Path::new(p).is_file()).collect();
    assert_eq!(kept.len(), 5, "{kept:?}");
    for k in &kept {
        let real = std::fs::canonicalize(k).unwrap();
        assert!(real.starts_with(std::fs::canonicalize(&y.kept).unwrap()), "{k}");
        assert_ne!(real.file_name().unwrap().to_ascii_lowercase(), "con");
    }
    let (rows, _) = y.undo(&trip).await;
    assert_eq!(rows.len(), 5);
    assert_eq!(text(&y.there, "' OR 1=1 --.txt").unwrap(), "from the server");
}
