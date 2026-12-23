//! Ranged upstream requests that race copies of themselves: googlevideo's edge cache sometimes
//! holds a request for seconds, and a copy 250 ms later usually lands on another server.

use std::time::Duration;

use reqwest::header::{HeaderValue, RANGE, USER_AGENT};
use tokio::task::JoinSet;
use tokio::time::Instant;

#[cfg(test)]
use crate::{Error, Result};

const HEDGE_DELAYS: [Duration; 6] = [
    Duration::ZERO,
    Duration::from_millis(120),
    Duration::from_millis(280),
    Duration::from_millis(500),
    Duration::from_millis(800),
    Duration::from_millis(1150),
];
/// Bounds response-header and first-chunk wait; the rest of the body can stream as long as needed.
const ATTEMPT_TIMEOUT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
pub(crate) struct OpenError {
    pub(crate) status: Option<u16>,
    pub(crate) message: String,
}

impl OpenError {
    fn transport(message: String) -> Self {
        Self { status: None, message }
    }

    fn status(code: u16) -> Self {
        Self { status: Some(code), message: format!("HTTP {code}") }
    }
}

/// Ranged GET response with its first body chunk already buffered.
pub(crate) struct OpenResponse {
    response: reqwest::Response,
    prefix: Option<Vec<u8>>,
}

impl OpenResponse {
    pub(crate) fn status(&self) -> reqwest::StatusCode {
        self.response.status()
    }

    pub(crate) fn headers(&self) -> &reqwest::header::HeaderMap {
        self.response.headers()
    }

    pub(crate) async fn chunk(&mut self) -> reqwest::Result<Option<Vec<u8>>> {
        if let Some(prefix) = self.prefix.take() {
            return Ok(Some(prefix));
        }
        Ok(self.response.chunk().await?.map(|chunk| chunk.to_vec()))
    }
}

/// Ranged GET with hedged attempts; returns the winner and its final URL.
#[cfg(test)]
pub(crate) async fn open_range(
    http: &reqwest::Client,
    url: &str,
    user_agent: Option<&str>,
    start: u64,
    end: u64,
) -> Result<(reqwest::Response, String)> {
    open_range_detailed(http, url, user_agent, start, end)
        .await
        .map_err(|err| Error::NoStream(format!("range request failed: {}", err.message)))
}

pub(crate) async fn open_range_detailed(
    http: &reqwest::Client,
    url: &str,
    user_agent: Option<&str>,
    start: u64,
    end: u64,
) -> std::result::Result<(reqwest::Response, String), OpenError> {
    let started = Instant::now();
    let deadlines: Vec<Instant> = HEDGE_DELAYS.iter().map(|delay| started + *delay).collect();
    let range = format!("bytes={start}-{end}");
    let mut next = 0;
    let mut attempts = JoinSet::new();
    let mut last_error = OpenError::transport("no upstream attempt was made".into());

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
            Some(Ok(Err(err))) => {
                if err.status.is_some() {
                    attempts.abort_all();
                    return Err(err);
                }
                last_error = err;
            }
            Some(Err(err)) => last_error = OpenError::transport(err.to_string()),
            None => {}
        }
    }
    Err(last_error)
}

/// Ranged GET that races until the first body chunk arrives, so a stalled edge cannot stall playback.
pub(crate) async fn open_range_playback(
    http: &reqwest::Client,
    url: &str,
    user_agent: Option<&str>,
    start: u64,
    end: u64,
) -> std::result::Result<(OpenResponse, String), OpenError> {
    let started = Instant::now();
    let deadlines: Vec<Instant> = HEDGE_DELAYS.iter().map(|delay| started + *delay).collect();
    let range = format!("bytes={start}-{end}");
    let mut next = 0;
    let mut attempts = JoinSet::new();
    let mut last_error = OpenError::transport("no upstream attempt was made".into());

    loop {
        while next < deadlines.len() && Instant::now() >= deadlines[next] {
            spawn_attempt_playback(&mut attempts, http, url, user_agent, &range);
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
            Some(Ok(Err(err))) => {
                if err.status.is_some() {
                    attempts.abort_all();
                    return Err(err);
                }
                last_error = err;
            }
            Some(Err(err)) => last_error = OpenError::transport(err.to_string()),
            None => {}
        }
    }
    Err(last_error)
}

fn spawn_attempt_playback(
    attempts: &mut JoinSet<std::result::Result<(OpenResponse, String), OpenError>>,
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
        let mut response = match tokio::time::timeout(ATTEMPT_TIMEOUT, request.send()).await {
            Ok(Ok(response)) => response,
            Ok(Err(err)) => return Err(OpenError::transport(err.to_string())),
            Err(_) => return Err(OpenError::transport("response headers timed out".into())),
        };
        if !matches!(response.status().as_u16(), 200 | 206) {
            return Err(OpenError::status(response.status().as_u16()));
        }
        let final_url = response.url().to_string();
        let first = loop {
            match tokio::time::timeout(ATTEMPT_TIMEOUT, response.chunk()).await {
                Ok(Ok(Some(chunk))) if chunk.is_empty() => continue,
                Ok(Ok(Some(chunk))) => break chunk.to_vec(),
                Ok(Ok(None)) => return Err(OpenError::transport("upstream returned no data".into())),
                Ok(Err(err)) => return Err(OpenError::transport(err.to_string())),
                Err(_) => return Err(OpenError::transport("first body chunk timed out".into())),
            }
        };
        Ok((OpenResponse { response, prefix: Some(first) }, final_url))
    });
}

fn spawn_attempt(
    attempts: &mut JoinSet<std::result::Result<(reqwest::Response, String), OpenError>>,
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
            Ok(Err(err)) => return Err(OpenError::transport(err.to_string())),
            Err(_) => return Err(OpenError::transport("response headers timed out".into())),
        };
        if !matches!(response.status().as_u16(), 200 | 206) {
            return Err(OpenError::status(response.status().as_u16()));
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

    fn stalled_body_server(body_stall: Duration) -> (String, Arc<AtomicUsize>) {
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
                    let body = b"hello";
                    let headers = format!(
                        "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-4/5\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    let _ = socket.write_all(headers.as_bytes());
                    if index == 0 {
                        let _ = socket.flush();
                        thread::sleep(body_stall);
                    }
                    let _ = socket.write_all(body);
                    let _ = socket.flush();
                });
            }
        });
        (format!("http://{addr}/audio"), accepted)
    }

    #[test]
    fn first_chunk_hedges_a_stalled_body() {
        let (url, accepted) = stalled_body_server(Duration::from_secs(2));
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let started = std::time::Instant::now();
        let (mut response, _) =
            runtime.block_on(open_range_playback(&reqwest::Client::new(), &url, Some("agent"), 0, 4)).unwrap();
        let elapsed = started.elapsed();
        assert!(elapsed < Duration::from_secs(1), "first-chunk hedge took {elapsed:?}");
        assert!(accepted.load(Ordering::SeqCst) >= 2, "should race another attempt");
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
