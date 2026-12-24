// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! The queue as a whole: folders, limits, conflicts, restarts, blocked sites.

mod support;

use ferrybox_lib::core::engine::{ConflictRule, Target};
use ferrybox_lib::core::queue::{Item, Queue, QueueSettings};
use ferrybox_lib::core::remote::local::from_native;
use ferrybox_lib::core::sites::{Hub, Protocol, Secrets, SiteConfig};
use ferrybox_lib::core::sites::{Connector, LOCAL};
use ferrybox_lib::db::Db;
use ferrybox_lib::error::{ErrorKind, Result};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use support::*;

#[derive(Default)]
struct MemorySecrets(Mutex<HashMap<i64, String>>);
impl Secrets for MemorySecrets {
    fn get(&self, id: i64) -> Result<Option<String>> {
        Ok(self.0.lock().unwrap().get(&id).cloned())
    }
    fn set(&self, id: i64, s: &str) -> Result<()> {
        self.0.lock().unwrap().insert(id, s.into());
        Ok(())
    }
    fn delete(&self, id: i64) -> Result<()> {
        self.0.lock().unwrap().remove(&id);
        Ok(())
    }
}

struct Yard {
    tmp: tempfile::TempDir,
    here: PathBuf,
    there: PathBuf,
    _server: Server,
    breaker: Breaker,
    hub: Arc<Hub>,
    db: Db,
    site: i64,
}

async fn yard() -> Yard {
    let tmp = scratch(env!("CARGO_TARGET_TMPDIR"));
    let (here, there) = (tmp.path().join("here"), tmp.path().join("there"));
    std::fs::create_dir_all(&here).unwrap();
    std::fs::create_dir_all(&there).unwrap();
    let server = sftp(&there, 0, SftpOptions::default()).await;
    let breaker = Breaker::new(server.port).await;
    let db = Db::open(&tmp.path().join("ferry.db")).unwrap();
    let hub = Arc::new(Hub::new(db.clone(), Arc::new(MemorySecrets::default())));
    let config = SiteConfig { protocol: Protocol::Sftp, host: "127.0.0.1".into(), port: breaker.port, user: USER.into(), ..Default::default() };
    let site = hub.save(None, "Pier", config, Some(PASSWORD.into())).unwrap().id;
    Yard { tmp, here, there, _server: server, breaker, hub, db, site }
}

impl Yard {
    async fn trust(&self) {
        let e = self.hub.get(self.site).await.err().unwrap();
        assert_eq!(e.kind, ErrorKind::HostKeyUnknown);
        let fp = e.data.unwrap()["fingerprint"].as_str().unwrap().to_string();
        self.hub.trust.accept("127.0.0.1", self.breaker.port, &fp).unwrap();
        self.hub.get(self.site).await.unwrap();
    }
    fn local(&self, n: &str) -> String {
        from_native(&self.here.join(n)).unwrap()
    }
    fn queue(&self) -> Arc<Queue> {
        let q = Queue::new(self.db.clone(), self.hub.clone(), false).unwrap();
        tokio::spawn(q.clone().run());
        q
    }
}

fn item(kind: &'static str, src: &str, dst: &str, rule: ConflictRule) -> Item {
    Item {
        kind,
        src_path: src.into(),
        dst_path: dst.into(),
        size: 0,
        rule,
        expect_source: None,
        expect_target: None,
        storage_class: None,
        mode: None,
    }
}

async fn until(q: &Queue, what: &str, f: impl Fn(&ferrybox_lib::core::queue::Counts) -> bool) {
    for _ in 0..1500 {
        if f(&q.counts().unwrap()) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never saw {what}: {:?} {:#?}", q.counts().unwrap(), q.page("all", 0, 5).unwrap());
}
async fn idle(q: &Queue) {
    until(q, "an idle queue", |c| c.queued + c.running == 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn whole_folders_arrive() {
    let y = yard().await;
    y.trust().await;
    for d in 0..5 {
        let dir = y.here.join(format!("site/d{d}/sub"));
        std::fs::create_dir_all(&dir).unwrap();
        for f in 0..20 {
            std::fs::write(dir.join(format!("f{f}.txt")), noise(1000 + f * 13, d as u64 * 100 + f as u64)).unwrap();
        }
    }
    std::fs::create_dir_all(y.here.join("site/empty")).unwrap();
    let q = y.queue();
    q.add(LOCAL, y.site, &[item("dir", &y.local("site"), "/www", ConflictRule::Ask)]).unwrap();
    idle(&q).await;
    let c = q.counts().unwrap();
    assert_eq!((c.failed, c.conflict, c.done), (0, 0, 100 + 5 + 5 + 1 + 1));
    for d in 0..5 {
        for f in 0..20 {
            let p = format!("d{d}/sub/f{f}.txt");
            assert_eq!(std::fs::read(y.here.join("site").join(&p)).unwrap(), std::fs::read(y.there.join("www").join(&p)).unwrap());
        }
    }
    assert!(y.there.join("www/empty").is_dir());
    assert!(q.add(y.site, y.site, &[item("dir", "/www", "/www/inside", ConflictRule::Ask)]).is_err());
}

#[tokio::test(flavor = "multi_thread")]
async fn survives_a_restart_in_the_middle() {
    let y = yard().await;
    y.trust().await;
    let data: Vec<Vec<u8>> = (0..6).map(|i| noise(3_000_000 + i, i as u64 + 1)).collect();
    std::fs::create_dir_all(y.here.join("set")).unwrap();
    for (i, d) in data.iter().enumerate() {
        std::fs::write(y.here.join(format!("set/{i}.bin")), d).unwrap();
    }
    let q = y.queue();
    q.limiter.set(6_000_000);
    q.add(LOCAL, y.site, &[item("dir", &y.local("set"), "/set", ConflictRule::Ask)]).unwrap();
    until(&q, "some bytes moved", |c| c.running > 1).await;
    tokio::time::sleep(Duration::from_millis(1200)).await;
    q.close(Duration::from_secs(5)).await;
    drop(q);

    // A new process would open the file again.
    let db = Db::open(&y.tmp.path().join("ferry.db")).unwrap();
    let partial: i64 = db
        .with(|c| Ok(c.query_row("SELECT count(*) FROM jobs WHERE state = 'queued' AND done > 0", [], |r| r.get(0))?))
        .unwrap();
    assert!(partial > 0, "at least one job must remember how far it got");
    let q = Queue::new(db, y.hub.clone(), true).unwrap();
    tokio::spawn(q.clone().run());
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(q.counts().unwrap().running, 0, "a held queue waits for the user");
    q.hold(false);
    idle(&q).await;
    assert_eq!(q.counts().unwrap().failed, 0);
    for (i, d) in data.iter().enumerate() {
        assert!(&std::fs::read(y.there.join(format!("set/{i}.bin"))).unwrap() == d, "file {i}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_line_is_retried_on_its_own() {
    let y = yard().await;
    y.trust().await;
    let data = noise(8_000_000, 4);
    std::fs::write(y.here.join("a.bin"), &data).unwrap();
    let q = y.queue();
    y.breaker.cut_after(3_000_000);
    q.add(LOCAL, y.site, &[item("file", &y.local("a.bin"), "/a.bin", ConflictRule::Ask)]).unwrap();
    idle(&q).await;
    let row = &q.page("all", 0, 1).unwrap()[0];
    assert_eq!(row.state, "done", "{row:?}");
    assert!(row.attempts > 0);
    assert!(std::fs::read(y.there.join("a.bin")).unwrap() == data);
}

/// Each try gets a little further, so the number of tries must not run out.
#[tokio::test(flavor = "multi_thread")]
async fn a_shaky_line_that_makes_progress_never_gives_up() {
    let y = yard().await;
    y.trust().await;
    let data = noise(9_000_000, 41);
    std::fs::write(y.here.join("a.bin"), &data).unwrap();
    let q = y.queue();
    q.configure(QueueSettings { max_attempts: 2, ..Default::default() });
    q.add(LOCAL, y.site, &[item("file", &y.local("a.bin"), "/a.bin", ConflictRule::Ask)]).unwrap();
    let mut ticks = q.subscribe();
    let mut told = false;
    for _ in 0..4 {
        let before = y.breaker.cuts();
        y.breaker.cut_after(1_800_000);
        while y.breaker.cuts() == before {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let waiting = tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                if let Some(r) = ticks.recv().await.unwrap().retrying {
                    break r;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("not waiting after {} cuts: {:?}", y.breaker.cuts(), q.page("all", 0, 1).unwrap()[0]));
        assert!(waiting.count == 1 && waiting.in_ms > 0 && !waiting.message.is_empty(), "{waiting:?}");
        told = true;
        q.try_now().unwrap();
    }
    idle(&q).await;
    assert!(told);
    assert_eq!(q.page("all", 0, 1).unwrap()[0].state, "done");
    assert!(std::fs::read(y.there.join("a.bin")).unwrap() == data);
}

#[tokio::test(flavor = "multi_thread")]
async fn an_unknown_host_blocks_quietly_until_trusted() {
    let y = yard().await;
    std::fs::write(y.here.join("a"), b"x").unwrap();
    let q = y.queue();
    q.add(LOCAL, y.site, &[item("file", &y.local("a"), "/a", ConflictRule::Ask)]).unwrap();
    let mut ticks = q.subscribe();
    let blocked = loop {
        let t = tokio::time::timeout(Duration::from_secs(20), ticks.recv()).await.unwrap().unwrap();
        if let Some(b) = t.blocked.first() {
            break b.clone();
        }
    };
    assert_eq!((blocked.site, blocked.error.kind), (y.site, ErrorKind::HostKeyUnknown));
    tokio::time::sleep(Duration::from_millis(700)).await;
    let c = q.counts().unwrap();
    assert_eq!((c.queued, c.failed), (1, 0));
    y.trust().await;
    q.unblock(y.site);
    idle(&q).await;
    assert_eq!(std::fs::read(y.there.join("a")).unwrap(), b"x");
}

#[tokio::test(flavor = "multi_thread")]
async fn conflicts_wait_for_an_answer_for_one_or_all() {
    let y = yard().await;
    y.trust().await;
    let mut items = vec![];
    for n in ["a", "b", "c"] {
        std::fs::write(y.here.join(n), format!("new {n}")).unwrap();
        std::fs::write(y.there.join(n), format!("old {n}!")).unwrap();
        items.push(item("file", &y.local(n), &format!("/{n}"), ConflictRule::Ask));
    }
    let q = y.queue();
    q.add(LOCAL, y.site, &items).unwrap();
    until(&q, "three conflicts", |c| c.conflict == 3).await;
    let rows = q.page("problems", 0, 10).unwrap();
    assert_eq!(rows[0].conflict.as_ref().unwrap().target.size, Some(6));
    q.decide(rows[0].id, ConflictRule::Skip, false).unwrap();
    until(&q, "one skipped", |c| c.skipped == 1 && c.conflict == 2).await;
    q.decide(rows[1].id, ConflictRule::Overwrite, true).unwrap();
    idle(&q).await;
    assert_eq!(std::fs::read_to_string(y.there.join("a")).unwrap(), "old a!");
    assert_eq!(std::fs::read_to_string(y.there.join("b")).unwrap(), "new b");
    assert_eq!(std::fs::read_to_string(y.there.join("c")).unwrap(), "new c");
}

#[tokio::test(flavor = "multi_thread")]
async fn pause_resume_cancel_one_job() {
    let y = yard().await;
    y.trust().await;
    let data = noise(6_000_000, 8);
    std::fs::write(y.here.join("a.bin"), &data).unwrap();
    let q = y.queue();
    q.limiter.set(2_000_000);
    let add = |to: &str| q.add(LOCAL, y.site, &[item("file", &y.local("a.bin"), to, ConflictRule::Ask)]).unwrap();
    add("/a.bin");
    until(&q, "a running job", |c| c.running == 1).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    let id = q.page("all", 0, 1).unwrap()[0].id;
    q.pause(&[id]).unwrap();
    until(&q, "a paused job", |c| c.paused == 1 && c.running == 0).await;
    let at = q.page("all", 0, 1).unwrap()[0].done;
    assert!(at > 0 && at < data.len() as u64);
    q.limiter.set(0);
    q.resume(&[id]).unwrap();
    idle(&q).await;
    assert!(std::fs::read(y.there.join("a.bin")).unwrap() == data);

    q.limiter.set(2_000_000);
    add("/b.bin");
    until(&q, "a running job", |c| c.running == 1).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    let id = q.page("active", 0, 1).unwrap()[0].id;
    q.cancel(&[id]).await.unwrap();
    until(&q, "a cancelled job", |c| c.cancelled == 1 && c.running == 0).await;
    let left: Vec<_> = std::fs::read_dir(&y.there).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left, ["a.bin"], "partial data must be gone");
}

#[tokio::test(flavor = "multi_thread")]
async fn deletions_wait_for_copies_and_check_again() {
    let y = yard().await;
    y.trust().await;
    let remote = y.hub.get(y.site).await.unwrap();
    std::fs::write(y.there.join("stale"), b"stale").unwrap();
    std::fs::write(y.there.join("edited"), b"seen").unwrap();
    let mut items = vec![item("file", &y.local("missing"), "/missing", ConflictRule::Overwrite)];
    for n in ["stale", "edited"] {
        let mut d = item("delete", "", &format!("/{n}"), ConflictRule::Overwrite);
        d.expect_target = Some(Target::Present(remote.stat(&format!("/{n}")).await.unwrap().unwrap().fingerprint()));
        items.push(d);
    }
    let q = y.queue();
    q.configure(QueueSettings { max_attempts: 1, ..Default::default() });
    q.add(LOCAL, y.site, &items).unwrap();
    until(&q, "the copy to fail", |c| c.failed == 1).await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(y.there.join("stale").exists(), "nothing is deleted while a copy is unfinished");
    // Someone edits one of the files before the copy succeeds.
    std::fs::write(y.there.join("edited"), b"changed later").unwrap();
    std::fs::write(y.here.join("missing"), b"here now").unwrap();
    q.resume(&q.ids(&["failed".into()]).unwrap()).unwrap();
    idle(&q).await;
    assert!(!y.there.join("stale").exists());
    assert!(y.there.join("edited").exists(), "a file that changed after the preview is kept");
}

#[tokio::test(flavor = "multi_thread")]
async fn the_speed_limit_holds_for_all_transfers_together() {
    let y = yard().await;
    y.trust().await;
    let items: Vec<_> = (0..4)
        .map(|i| {
            std::fs::write(y.here.join(i.to_string()), noise(3_000_000, i)).unwrap();
            item("file", &y.local(&i.to_string()), &format!("/{i}"), ConflictRule::Ask)
        })
        .collect();
    let q = y.queue();
    q.limiter.set(4_000_000);
    let t = std::time::Instant::now();
    q.add(LOCAL, y.site, &items).unwrap();
    idle(&q).await;
    let secs = t.elapsed().as_secs_f64();
    println!("12 MB at 4 MB/s took {secs:.2} s");
    assert_eq!(q.counts().unwrap().done, 4);
    assert!((2.4..4.5).contains(&secs), "{secs}");
}

/// Deletions run side by side, so a folder must wait for the files in it.
#[tokio::test(flavor = "multi_thread")]
async fn folders_go_after_everything_inside_them() {
    let y = yard().await;
    y.trust().await;
    let remote = y.hub.get(y.site).await.unwrap();
    let mut items = vec![];
    for d in 0..100 {
        std::fs::create_dir_all(y.there.join(format!("d{d}/deep"))).unwrap();
        for f in 0..20 {
            let p = format!("d{d}/deep/{f}");
            std::fs::write(y.there.join(&p), b"x").unwrap();
            let mut i = item("delete", "", &format!("/{p}"), ConflictRule::Overwrite);
            i.expect_target = Some(Target::Present(remote.stat(&format!("/{p}")).await.unwrap().unwrap().fingerprint()));
            items.push(i);
        }
        items.push(item("delete", "", &format!("/d{d}/deep"), ConflictRule::Overwrite));
        items.push(item("delete", "", &format!("/d{d}"), ConflictRule::Overwrite));
    }
    let q = y.queue();
    let t = std::time::Instant::now();
    q.add(LOCAL, y.site, &items).unwrap();
    idle(&q).await;
    println!("{} deletions in {:?}", items.len(), t.elapsed());
    let c = q.counts().unwrap();
    assert_eq!((c.done, c.skipped), (items.len() as u64, 0));
    assert_eq!(std::fs::read_dir(&y.there).unwrap().count(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn ten_thousand_jobs_stay_quick() {
    let y = yard().await;
    let q = Queue::new(y.db.clone(), y.hub.clone(), true).unwrap();
    let items: Vec<_> = (0..10_000).map(|i| item("file", &format!("C:/x/{i}"), &format!("/x/{i}"), ConflictRule::Ask)).collect();
    let t = std::time::Instant::now();
    q.add(LOCAL, y.site, &items).unwrap();
    let added = t.elapsed();
    let t = std::time::Instant::now();
    for i in 0..10 {
        assert_eq!(q.page("active", i * 900, 200).unwrap().len(), 200);
        q.counts().unwrap();
    }
    let read = t.elapsed() / 10;
    println!("added in {added:?}, one page and count in {read:?}");
    assert!(added < Duration::from_secs(8) && read < Duration::from_millis(250));
}
