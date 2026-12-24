// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
mod support;

use ferrybox_lib::core::edit::{Answer, EditState, Editor};
use ferrybox_lib::core::queue::Queue;
use ferrybox_lib::core::remote::local::native;
use ferrybox_lib::core::sites::{Connector, Hub, Protocol, Secrets, SiteConfig};
use ferrybox_lib::db::Db;
use ferrybox_lib::error::Result;
use std::sync::Arc;
use std::time::Duration;
use support::*;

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

#[tokio::test(flavor = "multi_thread")]
async fn saves_go_up_and_conflicts_are_noticed() {
    let tmp = scratch(env!("CARGO_TARGET_TMPDIR"));
    let there = tmp.path().join("there");
    std::fs::create_dir_all(&there).unwrap();
    std::fs::write(there.join("page.html"), "v1").unwrap();
    let s = sftp(&there, 0, SftpOptions::default()).await;
    let db = Db::open(&tmp.path().join("f.db")).unwrap();
    let hub = Arc::new(Hub::new(db.clone(), Arc::new(Fixed)));
    let c = SiteConfig { protocol: Protocol::Sftp, host: "127.0.0.1".into(), port: s.port, user: USER.into(), ..Default::default() };
    let site = hub.save(None, "x", c, Some(PASSWORD.into())).unwrap().id;
    let fp = hub.get(site).await.err().unwrap().data.unwrap()["fingerprint"].as_str().unwrap().to_string();
    hub.trust.accept("127.0.0.1", s.port, &fp).unwrap();

    let queue = Queue::new(db.clone(), hub.clone(), true).unwrap();
    let dir = tmp.path().join("edits");
    let ed = Editor::new(dir.clone(), db.clone(), hub.clone(), queue.clone()).unwrap();
    ed.watch().unwrap();
    let e = ed.open(site, "/page.html").await.unwrap();
    assert_eq!(std::fs::read_to_string(native(&e.local)).unwrap(), "v1");
    let state = |want: EditState, saves: u32| {
        let ed = ed.clone();
        async move {
            for _ in 0..500 {
                let now = ed.list().pop().unwrap();
                if now.state == want && now.saves >= saves {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            panic!("never became {want:?}: {:?}", ed.list());
        }
    };
    // Saved twice, as an editor would.
    std::fs::write(native(&e.local), "version two").unwrap();
    state(EditState::Synced, 1).await;
    assert_eq!(std::fs::read_to_string(there.join("page.html")).unwrap(), "version two");
    std::fs::write(native(&e.local), "third version").unwrap();
    state(EditState::Synced, 2).await;
    assert_eq!(std::fs::read_to_string(there.join("page.html")).unwrap(), "third version");

    // A colleague edits the same page.
    std::fs::write(there.join("page.html"), "colleague was here").unwrap();
    std::fs::write(native(&e.local), "my fourth").unwrap();
    state(EditState::Conflict, 2).await;
    assert_eq!(std::fs::read_to_string(there.join("page.html")).unwrap(), "colleague was here");
    assert!(ed.close(&e.id, false).is_err(), "unsent changes are not thrown away silently");
    ed.answer(&e.id, Answer::SaveCopy).await.unwrap();
    assert_eq!(std::fs::read_to_string(there.join("page (2).html")).unwrap(), "my fourth");
    assert_eq!(std::fs::read_to_string(there.join("page.html")).unwrap(), "colleague was here");

    // Reopened after a restart with a change made in between.
    drop(ed);
    let local = Editor::new(dir.clone(), db.clone(), hub.clone(), queue.clone()).unwrap().list().pop().unwrap().local;
    std::fs::write(native(&local), "offline change").unwrap();
    let ed = Editor::new(dir, db, hub, queue).unwrap();
    assert_eq!(ed.list()[0].state, EditState::Changed);
    ed.close(&e.id, true).unwrap();
    assert!(ed.list().is_empty() && !native(&local).exists());
    let left: Vec<_> = std::fs::read_dir(&there).unwrap().flatten().map(|e| e.file_name()).collect();
    assert_eq!(left.len(), 2, "{left:?}");
}
