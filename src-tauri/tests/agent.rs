// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Signing in through an SSH agent. The agent runs inside this test; the one
//! that holds the user's own keys is never asked. One test per process, because
//! it sets an environment variable.
#![cfg(all(windows, debug_assertions))]

mod support;

use ferrybox_lib::core::remote::Remote;
use ferrybox_lib::core::remote::sftp::{HostKeys, SftpConfig, SftpRemote, SshAuth};
use ferrybox_lib::error::ErrorKind;
use russh::keys::agent::client::AgentClient;
use std::sync::{Arc, Mutex};
use support::*;
use tokio::net::windows::named_pipe::ServerOptions;

#[derive(Default)]
struct Keys(Mutex<Vec<String>>);
impl HostKeys for Keys {
    fn known(&self, _: &str, _: u16) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
    fn offered(&self, _: &str, _: u16, _: &str, _: &str) {}
}

#[test]
fn the_agent_signs_in_and_a_missing_key_is_explained() {
    let pipe = format!(r"\\.\pipe\ferrybox-test-agent-{}", std::process::id());
    // SAFETY: nothing else runs yet that could read the environment.
    unsafe { std::env::set_var("FERRYBOX_TEST_AGENT", &pipe) };
    tokio::runtime::Runtime::new().unwrap().block_on(async {
        let first = ServerOptions::new().first_pipe_instance(true).create(&pipe).unwrap();
        let name = pipe.clone();
        let calls = futures::stream::unfold(first, move |server| {
            let name = name.clone();
            async move {
                if let Err(e) = server.connect().await {
                    return Some((Err(e), ServerOptions::new().create(&name).ok()?));
                }
                let next = ServerOptions::new().create(&name).ok()?;
                Some((Ok(server), next))
            }
        });
        tokio::spawn(russh::keys::agent::server::serve(Box::pin(calls), ()));

        let there = scratch(env!("CARGO_TARGET_TMPDIR"));
        std::fs::write(there.path().join("hello.txt"), b"ahoy").unwrap();
        let user = new_key();
        let opts = SftpOptions { user_key: Some(user.public_key().clone()), ..Default::default() };
        let host = opts.host_key.public_key().to_openssh().unwrap();
        let s = sftp(there.path(), 0, opts).await;
        let keys = Arc::new(Keys::default());
        keys.0.lock().unwrap().push(host);
        let cfg = || SftpConfig { host: "127.0.0.1".into(), port: s.port, user: USER.into(), auth: SshAuth::Agent, max_parallel: 2 };

        let empty = SftpRemote::connect(cfg(), keys.clone()).await.err().unwrap();
        assert_eq!((empty.kind, empty.message.as_str()), (ErrorKind::AuthFailed, "The SSH agent holds no keys."));

        let mut agent = AgentClient::connect_named_pipe(&pipe).await.unwrap();
        agent.add_identity(&new_key(), &[]).await.unwrap();
        let wrong = SftpRemote::connect(cfg(), keys.clone()).await.err().unwrap();
        assert_eq!(wrong.kind, ErrorKind::AuthFailed, "{wrong:?}");

        agent.add_identity(&user, &[]).await.unwrap();
        let r = SftpRemote::connect(cfg(), keys).await.unwrap();
        assert_eq!(r.stat("/hello.txt").await.unwrap().unwrap().size, Some(4));
    });
}
