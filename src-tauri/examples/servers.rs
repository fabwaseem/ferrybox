// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Local servers for trying Ferrybox and for the end-to-end tests. They listen on
//! 127.0.0.1 only and serve folders below the one given.
//!
//!     cargo run --example servers -- D:\path\to\fixtures

#[path = "../tests/support/mod.rs"]
mod support;

use support::*;

#[tokio::main]
async fn main() {
    let root = std::path::PathBuf::from(std::env::args().nth(1).expect("give a folder"));
    let dir = |n: &str| {
        let d = root.join(n);
        std::fs::create_dir_all(&d).unwrap();
        d
    };
    // Keys are kept, so the host stays the same between runs unless its file is deleted.
    let kept = |name: &str| {
        let file = root.join(name);
        russh::keys::load_secret_key(&file, None).unwrap_or_else(|_| {
            let k = new_key();
            std::fs::write(&file, k.to_openssh(Default::default()).unwrap().as_bytes()).unwrap();
            k
        })
    };
    let (key, user) = (kept("host.key"), kept("user.key"));
    let _a = sftp(&dir("sftp"), 14351, SftpOptions { host_key: key, user_key: Some(user.public_key().clone()), ..Default::default() }).await;
    let _b = ftp(&dir("ftp"), 14352, Some(self_signed(&root)), 14360..=14390).await;
    let _c = s3(&dir("s3"), 14353).await;
    let _d = webdav(&dir("dav"), 14354).await;
    println!("ready");
    // Ends with the program that started it.
    let mut line = String::new();
    let _ = tokio::task::spawn_blocking(move || std::io::stdin().read_line(&mut line)).await;
}
