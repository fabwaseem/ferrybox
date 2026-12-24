// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! One shared speed limit for every running transfer.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;
use tokio::sync::Mutex;
use tokio::time::Instant;

#[derive(Default)]
pub struct Limiter {
    /// Bytes per second; 0 means no limit.
    rate: AtomicU64,
    next: Mutex<Option<Instant>>,
}

impl Limiter {
    pub fn set(&self, bytes_per_second: u64) {
        self.rate.store(bytes_per_second, Ordering::Relaxed);
    }
    pub fn rate(&self) -> u64 {
        self.rate.load(Ordering::Relaxed)
    }
    /// Largest piece to send at once so progress and pausing stay responsive.
    pub fn piece(&self) -> usize {
        match self.rate() {
            0 => usize::MAX,
            r => ((r / 5) as usize).max(4 * 1024),
        }
    }
    pub async fn take(&self, bytes: usize) {
        let rate = self.rate();
        if rate == 0 {
            return;
        }
        let at = {
            let mut next = self.next.lock().await;
            let now = Instant::now();
            let at = next.map_or(now, |n| n.max(now));
            *next = Some(at + Duration::from_secs_f64(bytes as f64 / rate as f64));
            at
        };
        tokio::time::sleep_until(at).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn holds_the_line_across_tasks() {
        let l = std::sync::Arc::new(Limiter::default());
        l.set(100_000);
        let t = Instant::now();
        let tasks: Vec<_> = (0..4)
            .map(|_| {
                let l = l.clone();
                tokio::spawn(async move {
                    for _ in 0..10 {
                        l.take(10_000).await;
                    }
                })
            })
            .collect();
        for t in tasks {
            t.await.unwrap();
        }
        let s = t.elapsed().as_secs_f64();
        assert!((3.8..4.2).contains(&s), "400 kB at 100 kB/s took {s}");
    }
}
