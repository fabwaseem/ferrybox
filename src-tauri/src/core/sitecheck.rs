// SPDX-License-Identifier: AGPL-3.0-only
// Copyright (C) 2026 Waseem Anjum

//! Asks a web page whether it still answers, before and after a delivery.
//! Only for an address the user typed in for that route.

use crate::error::{AppError, Result};
use futures::StreamExt;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Look {
    pub status: Option<u16>,
    pub ms: u64,
    /// The page answered as a visitor would want it to.
    pub well: bool,
    /// What is wrong, in plain words.
    pub problem: Option<String>,
}

const MOST: usize = 512 * 1024;

pub fn check_address(web: &str) -> Result<String> {
    let web = web.trim();
    let web = if web.contains("://") { web.to_string() } else { format!("https://{web}") };
    let bad = || AppError::invalid("This is not a web address.").hint("Type it as in a browser, such as https://example.com.");
    let u = reqwest::Url::parse(&web).map_err(|_| bad())?;
    if !matches!(u.scheme(), "http" | "https") || u.host_str().is_none_or(str::is_empty) || !u.username().is_empty() || u.password().is_some() || web.len() > 1000 {
        return Err(bad());
    }
    Ok(u.to_string())
}

/// Errors that sites show with an ordinary "200 OK".
fn visible_error(body: &str) -> Option<&'static str> {
    const SIGNS: [(&str, &str); 5] = [
        ("<b>Fatal error</b>:", "The page shows a PHP error."),
        ("<b>Parse error</b>:", "The page shows a PHP error."),
        ("PHP Fatal error:", "The page shows a PHP error."),
        ("There has been a critical error on this website", "WordPress reports a critical error."),
        ("Error establishing a database connection", "The site cannot reach its database."),
    ];
    SIGNS.iter().find(|(s, _)| body.contains(s)).map(|(_, m)| *m)
}

pub async fn look(web: &str) -> Look {
    let began = Instant::now();
    let done = |status, problem: Option<String>| Look { status, ms: began.elapsed().as_millis() as u64, well: problem.is_none(), problem };
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::limited(5))
        .user_agent("Ferrybox")
        .build();
    let Ok(client) = client else { return done(None, Some("The page could not be opened.".into())) };
    let r = match client.get(web).header("Cache-Control", "no-cache").send().await {
        Ok(r) => r,
        Err(e) if e.is_timeout() => return done(None, Some("The page did not answer within 20 seconds.".into())),
        Err(e) if e.is_redirect() => return done(None, Some("The page sends visitors in circles.".into())),
        Err(_) => return done(None, Some("The site could not be reached.".into())),
    };
    let status = r.status();
    if !status.is_success() {
        return done(Some(status.as_u16()), Some(format!("The page answers with error {}.", status.as_u16())));
    }
    let mut body = vec![];
    let mut s = r.bytes_stream();
    while let Some(Ok(b)) = s.next().await {
        body.extend_from_slice(&b);
        if body.len() > MOST {
            break;
        }
    }
    if body.iter().all(u8::is_ascii_whitespace) {
        return done(Some(status.as_u16()), Some("The page is empty.".into()));
    }
    done(Some(status.as_u16()), visible_error(&String::from_utf8_lossy(&body)).map(str::to_string))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn only_web_addresses() {
        assert_eq!(check_address(" example.com/menu ").unwrap(), "https://example.com/menu");
        for bad in ["", "file:///c:/x", "ftp://a.b", "https://", "https://me:secret@example.com", "javascript:alert(1)"] {
            assert!(check_address(bad).is_err(), "{bad}");
        }
    }

    #[tokio::test]
    async fn a_page_that_broke_is_noticed_even_with_200() {
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let web = format!("http://{}", l.local_addr().unwrap());
        tokio::spawn(async move {
            for (code, body) in [("200 OK", "<h1>Bakery</h1>"), ("500 Oops", "x"), ("200 OK", " <b>Fatal error</b>: Uncaught"), ("200 OK", "")] {
                let (mut s, _) = l.accept().await.unwrap();
                let mut b = [0; 2048];
                let _ = s.read(&mut b).await;
                let _ = s.write_all(format!("HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
            }
        });
        assert!(look(&web).await.well);
        let l = look(&web).await;
        assert_eq!((l.status, l.well), (Some(500), false));
        assert!(look(&web).await.problem.unwrap().contains("PHP"));
        assert!(look(&web).await.problem.unwrap().contains("empty"));
        assert_eq!(look("http://127.0.0.1:9").await.status, None);
    }
}
