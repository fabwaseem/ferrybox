// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum
use super::{App, ask, clean};
use crate::core::engine::read_all;
use crate::core::remote::path;
use crate::core::sites::Connector;
use crate::error::{AppError, Result};
use crate::state::{AppState, Preview, lock};
use http::{Response, StatusCode, header};
use serde::Serialize;
use tauri::{AppHandle, Manager, UriSchemeResponder};

const TEXT_LIMIT: u64 = 256 * 1024;
const IMAGE_LIMIT: u64 = 64 * 1024 * 1024;
/// Largest answer to one request for part of a video.
const PIECE: u64 = 2 * 1024 * 1024;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    /// `image`, `video`, `audio`, `text`, `binary` or `tooLarge`
    kind: &'static str,
    url: Option<String>,
    token: Option<String>,
    text: Option<String>,
    truncated: bool,
    size: u64,
}

fn media(name: &str) -> Option<(&'static str, &'static str)> {
    let ext = name.rsplit_once('.')?.1.to_ascii_lowercase();
    Some(match ext.as_str() {
        "png" => ("image", "image/png"),
        "jpg" | "jpeg" => ("image", "image/jpeg"),
        "gif" => ("image", "image/gif"),
        "webp" => ("image", "image/webp"),
        "avif" => ("image", "image/avif"),
        "bmp" => ("image", "image/bmp"),
        "ico" => ("image", "image/x-icon"),
        "svg" => ("image", "image/svg+xml"),
        "mp4" | "m4v" | "mov" => ("video", "video/mp4"),
        "webm" => ("video", "video/webm"),
        "ogv" => ("video", "video/ogg"),
        "mp3" => ("audio", "audio/mpeg"),
        "m4a" => ("audio", "audio/mp4"),
        "wav" => ("audio", "audio/wav"),
        "ogg" | "oga" => ("audio", "audio/ogg"),
        "flac" => ("audio", "audio/flac"),
        _ => return None,
    })
}

/// Text in the usual encodings, or nothing if it looks like something else.
fn decode(raw: &[u8]) -> Option<String> {
    let wide = |b: &[u8], f: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| f(*c)).collect::<Vec<_>>())
    };
    match raw {
        [0xff, 0xfe, rest @ ..] => return Some(wide(rest, u16::from_le_bytes)),
        [0xfe, 0xff, rest @ ..] => return Some(wide(rest, u16::from_be_bytes)),
        _ => {}
    }
    if raw.contains(&0) {
        return None;
    }
    let raw = raw.strip_prefix(b"\xef\xbb\xbf").unwrap_or(raw);
    match std::str::from_utf8(raw) {
        Ok(s) => Some(s.into()),
        // Cut in the middle of a character at the size limit.
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&raw[..e.valid_up_to()]).ok().map(Into::into),
        Err(_) => {
            let odd = raw.iter().filter(|b| **b < 9 || (14..32).contains(*b)).count();
            (odd * 50 <= raw.len()).then(|| raw.iter().map(|b| *b as char).collect())
        }
    }
}

#[tauri::command]
pub async fn preview_open(state: App<'_>, site: i64, path: String) -> Result<Opened> {
    let p = clean(site, &path)?;
    let e = ask!(state, site, |r| r.stat(&p).await)?.ok_or_else(|| AppError::not_found(&p))?;
    if !e.is_file_like() {
        return Err(AppError::invalid("Only files have a preview."));
    }
    let size = e.size.unwrap_or(0);
    let mut out = Opened { kind: "binary", url: None, token: None, text: None, truncated: false, size };
    if let Some((kind, mime)) = media(path::name(&p)) {
        if kind == "image" && size > IMAGE_LIMIT {
            out.kind = "tooLarge";
            return Ok(out);
        }
        let token = uuid::Uuid::new_v4().simple().to_string();
        lock(&state.previews).insert(token.clone(), Preview { site, path: p, size, mime: mime.into() });
        out.kind = kind;
        out.url = Some(if cfg!(windows) { format!("http://ferry.localhost/{token}") } else { format!("ferry://localhost/{token}") });
        out.token = Some(token);
        return Ok(out);
    }
    let want = size.min(TEXT_LIMIT);
    let raw = if want == 0 { vec![] } else { ask!(state, site, |r| read_all(&*r, &p, 0, want).await)? };
    if let Some(t) = decode(&raw) {
        out.kind = "text";
        out.text = Some(t);
        out.truncated = size > want;
    }
    Ok(out)
}

#[tauri::command]
pub async fn preview_close(state: App<'_>, token: String) -> Result<()> {
    lock(&state.previews).remove(&token);
    Ok(())
}

/// First and last byte asked for, if the header makes sense.
fn range(h: &str, size: u64) -> Option<(u64, u64)> {
    let (a, b) = h.strip_prefix("bytes=")?.split(',').next()?.trim().split_once('-')?;
    let (from, to) = match (a.parse::<u64>(), b.parse::<u64>()) {
        (Ok(a), Ok(b)) => (a, b),
        (Ok(a), Err(_)) if b.is_empty() => (a, size.checked_sub(1)?),
        (Err(_), Ok(n)) if a.is_empty() => (size.saturating_sub(n), size.checked_sub(1)?),
        _ => return None,
    };
    let to = to.min(size.checked_sub(1)?).min(from.saturating_add(PIECE - 1));
    (from <= to).then_some((from, to))
}

async fn answer(state: &AppState, token: &str, wanted: Option<&str>) -> Result<Response<Vec<u8>>, StatusCode> {
    let p = lock(&state.previews).get(token).cloned().ok_or(StatusCode::NOT_FOUND)?;
    let part = match wanted {
        Some(h) => Some(range(h, p.size).ok_or(StatusCode::RANGE_NOT_SATISFIABLE)?),
        None if p.size > IMAGE_LIMIT => Some((0, PIECE - 1)),
        None => None,
    };
    let (from, len) = part.map_or((0, p.size), |(a, b)| (a, b - a + 1));
    let body = if len == 0 {
        vec![]
    } else {
        let remote = state.hub.get(p.site).await.map_err(|_| StatusCode::BAD_GATEWAY)?;
        read_all(&*remote, &p.path, from, len).await.map_err(|_| StatusCode::BAD_GATEWAY)?
    };
    let mut r = Response::builder()
        .header(header::CONTENT_TYPE, &p.mime)
        .header(header::ACCEPT_RANGES, "bytes")
        .header(header::CACHE_CONTROL, "no-store")
        .header("x-content-type-options", "nosniff")
        // An SVG from a server must stay a picture.
        .header(header::CONTENT_SECURITY_POLICY, "default-src 'none'; style-src 'unsafe-inline'; sandbox");
    if let Some((a, b)) = part {
        r = r.status(StatusCode::PARTIAL_CONTENT).header(header::CONTENT_RANGE, format!("bytes {a}-{b}/{}", p.size));
    }
    r.body(body).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

pub fn serve(app: AppHandle, request: http::Request<Vec<u8>>, responder: UriSchemeResponder) {
    tauri::async_runtime::spawn(async move {
        let token = request.uri().path().trim_start_matches('/').to_string();
        let wanted = request.headers().get(header::RANGE).and_then(|h| h.to_str().ok()).map(String::from);
        let r = answer(&app.state::<AppState>(), &token, wanted.as_deref()).await.unwrap_or_else(|s| {
            let mut r = Response::new(vec![]);
            *r.status_mut() = s;
            r
        });
        responder.respond(r);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges() {
        assert_eq!(range("bytes=0-", 10), Some((0, 9)));
        assert_eq!(range("bytes=4-6", 10), Some((4, 6)));
        assert_eq!(range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(range("bytes=5-999", 10), Some((5, 9)));
        assert_eq!(range("bytes=10-", 10), None);
        assert_eq!(range("bytes=0-", 0), None);
        assert_eq!(range("lines=1-2", 10), None);
        assert_eq!(range("bytes=0-", PIECE * 3), Some((0, PIECE - 1)));
    }

    #[test]
    fn text_or_not() {
        assert_eq!(decode("grüß".as_bytes()).as_deref(), Some("grüß"));
        assert_eq!(decode(&"grüß".as_bytes()[..3]).as_deref(), Some("gr"));
        assert_eq!(decode(b"\xff\xfeh\0i\0").as_deref(), Some("hi"));
        assert_eq!(decode(b"caf\xe9 au lait").as_deref(), Some("café au lait"));
        assert_eq!(decode(b"PK\x03\x04\0\0"), None);
    }
}
