// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! A TCP line that is always read, even while something is being sent.
//!
//! An SSH line carries uploads and downloads at once. The SSH library does not
//! read while it waits for room to send. If the server does the same, both wait
//! for each other for ever. Taking in what arrives right away prevents that.

use bytes::{Buf, Bytes, BytesMut};
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll, ready};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::net::tcp::OwnedWriteHalf;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

const PART: usize = 32 * 1024;
/// 128 MB at most, more than the windows of all channels together. A server that
/// sends more than it was allowed to only slows itself down.
const PARTS: usize = 4096;

pub struct Pump {
    arrived: mpsc::Receiver<io::Result<Bytes>>,
    now: Bytes,
    out: OwnedWriteHalf,
    reader: JoinHandle<()>,
}

impl Pump {
    pub fn new(line: TcpStream) -> Self {
        let (mut from, out) = line.into_split();
        let (tx, arrived) = mpsc::channel(PARTS);
        let reader = tokio::spawn(async move {
            let mut buf = BytesMut::new();
            loop {
                buf.reserve(PART);
                let part = match from.read_buf(&mut buf).await {
                    Ok(0) => return,
                    Ok(_) => Ok(buf.split().freeze()),
                    Err(e) => Err(e),
                };
                let last = part.is_err();
                if tx.send(part).await.is_err() || last {
                    return;
                }
            }
        });
        Self { arrived, now: Bytes::new(), out, reader }
    }
}

impl Drop for Pump {
    fn drop(&mut self) {
        self.reader.abort();
    }
}

impl AsyncRead for Pump {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        if self.now.is_empty() {
            match ready!(self.arrived.poll_recv(cx)) {
                Some(part) => self.now = part?,
                None => return Poll::Ready(Ok(())),
            }
        }
        let n = self.now.len().min(buf.remaining());
        buf.put_slice(&self.now[..n]);
        self.now.advance(n);
        Poll::Ready(Ok(()))
    }
}

impl AsyncWrite for Pump {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, b: &[u8]) -> Poll<io::Result<usize>> {
        Pin::new(&mut self.out).poll_write(cx, b)
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.out).poll_flush(cx)
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.out).poll_shutdown(cx)
    }
}
