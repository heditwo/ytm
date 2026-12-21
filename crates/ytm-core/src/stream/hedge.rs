//! Ranged upstream requests that race copies of themselves.
//!
//! googlevideo's edge cache sometimes holds a request for seconds. A second copy a quarter of a
//! second later usually lands on another server and answers at once, so the first response to
//! arrive wins and the rest are aborted.

use std::time::Duration;

use reqwest::header::{HeaderValue, RANGE, USER_AGENT};
use tokio::task::JoinSet;
use tokio::time::Instant;

use crate::{Error, Result};

const HEDGE_DELAYS: [Duration; 3] = [Duration::ZERO, Duration::from_millis(250), Duration::from_millis(600)];
/// Bounds the wait for response headers only; the body can stream for as long as it needs.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(20);

/// Sends a ranged GET, hedging until one attempt answers with a partial or full response.
/// Returns the winning response and its final URL after redirects.
pub(crate) async fn open_range(
    http: &reqwest::Client,
    url: &str,
    user_agent: Option<&str>,
    start: u64,
    end: u64,
) -> Result<(reqwest::Response, String)> {
    let started = Instant::now();
    let deadlines: Vec<Instant> = HEDGE_DELAYS.iter().map(|delay| started + *delay).collect();
    let range = format!("bytes={start}-{end}");
    let mut next = 0;
    let mut attempts = JoinSet::new();
    let mut last_error = String::from("no upstream attempt was made");

    loop {
        while next < deadlines.len() && Instant::now() >= deadlines[next] {
            spawn_attempt(&mut attempts, http, url, user_agent, &range);
            next += 1;
        }
        if attempts.is_empty() {
            if next < deadlines.len() {
                tokio::time::sleep_until(deadlines[next]).await;
                continue;
            }
            break;
        }
        let result = if next < deadlines.len() {
            tokio::time::timeout_at(deadlines[next], attempts.join_next()).await.ok()
        } else {
            Some(attempts.join_next().await)
        };
        let Some(result) = result else { continue };
        match result {
            Some(Ok(Ok((response, final_url)))) => {
                attempts.abort_all();
                return Ok((response, final_url));
            }
            Some(Ok(Err(err))) => last_error = err,
            Some(Err(err)) => last_error = err.to_string(),
            None => {}
        }
    }
    Err(Error::NoStream(format!("upstream range request failed: {last_error}")))
}

fn spawn_attempt(
    attempts: &mut JoinSet<std::result::Result<(reqwest::Response, String), String>>,
    http: &reqwest::Client,
    url: &str,
    user_agent: Option<&str>,
    range: &str,
) {
    let http = http.clone();
    let url = url.to_owned();
    let user_agent = user_agent.map(str::to_owned);
    let range = HeaderValue::from_str(range).ok();
    attempts.spawn(async move {
        let mut request = http.get(&url);
        if let Some(range) = range {
            request = request.header(RANGE, range);
        }
        if let Some(agent) = user_agent {
            request = request.header(USER_AGENT, agent);
        }
        let response = match tokio::time::timeout(ATTEMPT_TIMEOUT, request.send()).await {
            Ok(Ok(response)) => response,
            Ok(Err(err)) => return Err(err.to_string()),
            Err(_) => return Err("response headers timed out".into()),
        };
        if !matches!(response.status().as_u16(), 200 | 206) {
            return Err(format!("HTTP {}", response.status()));
        }
        let final_url = response.url().to_string();
        Ok((response, final_url))
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::thread;

    fn delayed_server(delay_first: Duration) -> (String, Arc<AtomicUsize>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let accepted = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&accepted);
        thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let index = counter.fetch_add(1, Ordering::SeqCst);
                thread::spawn(move || {
                    let mut socket = socket;
                    let mut buf = [0u8; 2048];
                    let mut request = Vec::new();
                    while !request.windows(4).any(|w| w == b"\r\n\r\n") {
                        match socket.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => request.extend_from_slice(&buf[..n]),
                        }
                    }
                    if index == 0 {
                        thread::sleep(delay_first);
                    }
                    let body = b"hello";
                    let headers = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-4/5\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(headers.as_bytes());
                    let _ = socket.write_all(body);
                });
            }
        });
        (format!("http://{addr}/audio"), accepted)
    }

    #[test]
    fn second_hedge_wins_when_first_response_is_slow() {
        let (url, accepted) = delayed_server(Duration::from_secs(2));
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let started = std::time::Instant::now();
        let (mut response, _) =
            runtime.block_on(open_range(&reqwest::Client::new(), &url, Some("agent"), 0, 4)).unwrap();
        let elapsed = started.elapsed();
        assert!(elapsed < Duration::from_secs(1), "hedge took {elapsed:?}");
        assert!(accepted.load(Ordering::SeqCst) >= 2, "should send a hedge");
        let mut body = Vec::new();
        while let Some(chunk) = runtime.block_on(response.chunk()).unwrap() {
            body.extend_from_slice(&chunk);
        }
        assert_eq!(body, b"hello");
    }

    #[test]
    fn first_response_wins_when_it_is_fast() {
        let (url, accepted) = delayed_server(Duration::ZERO);
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let started = std::time::Instant::now();
        let (mut response, _) = runtime.block_on(open_range(&reqwest::Client::new(), &url, None, 0, 4)).unwrap();
        assert!(started.elapsed() < Duration::from_millis(200));
        assert_eq!(accepted.load(Ordering::SeqCst), 1);
        let _ = runtime.block_on(response.chunk()).unwrap();
    }
}
