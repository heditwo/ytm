//! Loopback HTTP server mpv reads from. Ranges come from the disk file, the in-memory head, or
//! hedged upstream fetches; sequential reads from byte 0 are written through to the audio cache.

use std::collections::hash_map::RandomState;
use std::fs::File;
use std::hash::{BuildHasher, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use tokio::runtime::{Handle, Runtime};
use tokio::task::JoinHandle;

use super::disk_cache::{AudioWriter, DiskCache};
use super::source::{self, HEAD_CAP, SourceRegistry, TrackSource};
use crate::{Error, Result};

const FIRST_CHUNK: u64 = 1024 * 1024;
const MAX_CHUNK: u64 = 4 * 1024 * 1024;
const BODY_SLICE: usize = 64 * 1024;
const MAX_CONNECTIONS: usize = 32;
const MAX_REQUEST_LINE: usize = 4096;
const MAX_HEADER_LINE: usize = 8192;
const MAX_HEADER_BYTES: usize = 16 * 1024;
const MAX_HEADERS: usize = 64;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(5);
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);
const STREAM_RECOVERIES: usize = 8;
const RECOVERY_BACKOFF: Duration = Duration::from_millis(100);
const TOKEN_LENGTH: usize = 32;
const TOKEN_ALPHABET: &[u8; 64] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_";
static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) struct Proxy {
    state: Arc<ProxyState>,
    addr: OnceLock<std::result::Result<SocketAddr, String>>,
}

pub(crate) struct ProxyState {
    runtime: OnceLock<Arc<Runtime>>,
    handle: OnceLock<Handle>,
    http: reqwest::Client,
    sources: Arc<SourceRegistry>,
    disk: Arc<DiskCache>,
    token: String,
    connections: Arc<AtomicUsize>,
}

impl ProxyState {
    fn handle(&self) -> &Handle {
        self.handle.get().expect("proxy server is bound")
    }
}

impl Proxy {
    pub(crate) fn new(http: reqwest::Client, sources: Arc<SourceRegistry>, disk: Arc<DiskCache>) -> Self {
        Self {
            state: Arc::new(ProxyState {
                runtime: OnceLock::new(),
                handle: OnceLock::new(),
                http,
                sources,
                disk,
                token: new_token(),
                connections: Arc::default(),
            }),
            addr: OnceLock::new(),
        }
    }

    pub(crate) fn url_for(&self, track_id: &str) -> Result<String> {
        let addr = match self.addr.get_or_init(|| self.bind().map_err(|err| err.to_string())) {
            Ok(addr) => *addr,
            Err(err) => {
                return Err(Error::Io(std::io::Error::new(std::io::ErrorKind::AddrNotAvailable, err.clone())));
            }
        };
        Ok(format!("http://{addr}/{}/{}", self.state.token, track_id))
    }

    fn bind(&self) -> std::io::Result<SocketAddr> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let addr = listener.local_addr()?;
        if self.state.runtime.get().is_none() {
            let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
            let _ = self.state.runtime.set(Arc::new(runtime));
        }
        let runtime = self.state.runtime.get().expect("proxy runtime initialized");
        let _ = self.state.handle.set(runtime.handle().clone());
        let state = Arc::clone(&self.state);
        thread::Builder::new().name("ytm-proxy".into()).spawn(move || {
            for socket in listener.incoming() {
                let Ok(mut socket) = socket else {
                    thread::sleep(Duration::from_millis(10));
                    continue;
                };
                let Some(slot) = ConnectionSlot::try_acquire(Arc::clone(&state.connections)) else {
                    socket.set_write_timeout(Some(WRITE_TIMEOUT)).ok();
                    let _ = reject_request(&mut socket, "503 Service Unavailable");
                    continue;
                };
                let state = Arc::clone(&state);
                let _ = thread::Builder::new().name("ytm-proxy-conn".into()).spawn(move || {
                    let _slot = slot;
                    if let Err(err) = handle_connection(socket, state)
                        && !is_client_gone(&err)
                    {
                        eprintln!("ytm: proxy connection failed: {err}");
                    }
                });
            }
        })?;
        Ok(addr)
    }
}

struct RequestHead {
    method: String,
    target: String,
    range_header: Option<String>,
}

enum RequestReadError {
    Io(std::io::Error),
    TooLarge,
}

impl From<std::io::Error> for RequestReadError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}

struct ConnectionSlot {
    count: Arc<AtomicUsize>,
}

impl ConnectionSlot {
    fn try_acquire(count: Arc<AtomicUsize>) -> Option<Self> {
        let mut current = count.load(Ordering::Acquire);
        loop {
            if current >= MAX_CONNECTIONS {
                return None;
            }
            match count.compare_exchange_weak(current, current + 1, Ordering::AcqRel, Ordering::Acquire) {
                Ok(_) => return Some(Self { count }),
                Err(actual) => current = actual,
            }
        }
    }
}

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        self.count.fetch_sub(1, Ordering::AcqRel);
    }
}

fn new_token() -> String {
    let mut token = String::with_capacity(TOKEN_LENGTH);
    while token.len() < TOKEN_LENGTH {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(TOKEN_COUNTER.fetch_add(1, Ordering::Relaxed));
        hasher.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        hasher.write_u32(std::process::id());
        let mut bits = hasher.finish();
        for _ in 0..8 {
            if token.len() == TOKEN_LENGTH {
                break;
            }
            token.push(TOKEN_ALPHABET[(bits & 63) as usize] as char);
            bits >>= 8;
        }
    }
    token
}

fn read_line_limited(reader: &mut impl BufRead, max: usize) -> std::result::Result<Option<Vec<u8>>, RequestReadError> {
    let mut line = Vec::new();
    loop {
        let buf = reader.fill_buf()?;
        if buf.is_empty() {
            return if line.is_empty() { Ok(None) } else { Ok(Some(line)) };
        }
        let (chunk_len, done) = match buf.iter().position(|&byte| byte == b'\n') {
            Some(index) => (index + 1, true),
            None => (buf.len(), false),
        };
        if line.len() + chunk_len > max {
            return Err(RequestReadError::TooLarge);
        }
        line.extend_from_slice(&buf[..chunk_len]);
        reader.consume(chunk_len);
        if done {
            return Ok(Some(line));
        }
    }
}

fn read_request_head(socket: &mut TcpStream) -> std::result::Result<Option<RequestHead>, RequestReadError> {
    let mut reader = BufReader::with_capacity(1024, socket);
    let Some(line) = read_line_limited(&mut reader, MAX_REQUEST_LINE)? else {
        return Ok(None);
    };
    let line = String::from_utf8_lossy(&line);
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_owned();
    let target = parts.next().unwrap_or("").to_owned();
    let mut range_header = None;
    let mut header_bytes = 0usize;
    let mut header_count = 0usize;
    while let Some(line) = read_line_limited(&mut reader, MAX_HEADER_LINE)? {
        if line == b"\r\n" || line == b"\n" {
            break;
        }
        header_count += 1;
        header_bytes += line.len();
        if header_count > MAX_HEADERS || header_bytes > MAX_HEADER_BYTES {
            return Err(RequestReadError::TooLarge);
        }
        let line = String::from_utf8_lossy(&line);
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("range")
        {
            range_header = Some(value.trim().to_owned());
        }
    }
    Ok(Some(RequestHead { method, target, range_header }))
}

fn handle_connection(mut socket: TcpStream, state: Arc<ProxyState>) -> Result<()> {
    socket.set_nodelay(true).ok();
    socket.set_read_timeout(Some(REQUEST_TIMEOUT))?;
    // No write timeout: a paused player stops reading until its demuxer cache drains, and a
    // timed-out write would truncate an otherwise valid response. A closed client fails the write.
    socket.set_write_timeout(None)?;
    let request = match read_request_head(&mut socket) {
        Ok(Some(request)) => request,
        Ok(None) => return Ok(()),
        Err(RequestReadError::TooLarge) => {
            return reject_request(&mut socket, "431 Request Header Fields Too Large");
        }
        Err(RequestReadError::Io(err))
            if matches!(err.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) =>
        {
            return send_error(&mut socket, "408 Request Timeout", None);
        }
        Err(RequestReadError::Io(err)) => return Err(err.into()),
    };
    let RequestHead { method, target, range_header } = request;
    if method != "GET" && method != "HEAD" {
        return send_error(&mut socket, "405 Method Not Allowed", None);
    }
    let path = target.split(['?', '#']).next().unwrap_or("");
    let mut segments = path.split('/').filter(|part| !part.is_empty());
    let token = segments.next().unwrap_or("");
    let track_id = segments.next().unwrap_or("");
    if segments.next().is_some() || token != state.token || track_id.is_empty() {
        return send_error(&mut socket, "404 Not Found", None);
    }
    let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel();
    let done = Arc::new(AtomicBool::new(false));
    let watch_done = Arc::clone(&done);
    let watch_socket = socket.try_clone()?;
    let _ = thread::Builder::new().name("ytm-proxy-watch".into()).spawn(move || {
        let _ = watch_socket.set_read_timeout(Some(Duration::from_millis(50)));
        let mut byte = [0u8; 1];
        loop {
            if watch_done.load(Ordering::Relaxed) {
                return;
            }
            match watch_socket.peek(&mut byte) {
                Ok(0) => {
                    let _ = cancel_tx.send(());
                    return;
                }
                Ok(_) => thread::sleep(Duration::from_millis(10)),
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut | std::io::ErrorKind::Interrupted
                    ) => {}
                Err(_) => {
                    let _ = cancel_tx.send(());
                    return;
                }
            }
        }
    });
    state.handle().block_on(async {
        tokio::select! {
            _ = serve_connection(&state, &method, track_id, range_header.as_deref(), &mut socket) => {}
            _ = cancel_rx => {}
        }
    });
    done.store(true, Ordering::Relaxed);
    Ok(())
}

async fn serve_connection(
    state: &ProxyState,
    method: &str,
    track_id: &str,
    range_header: Option<&str>,
    socket: &mut TcpStream,
) {
    if let Some(path) = state.disk.audio_file(track_id) {
        let total = std::fs::metadata(&path).map(|meta| meta.len()).unwrap_or(0);
        let mime = mime_for_path(&path);
        let _ = serve_file(socket, &path, method, range_header, total, mime);
        return;
    }
    let Some(source) = state.sources.get(track_id) else {
        let _ = send_error(socket, "404 Not Found", None);
        return;
    };
    let total = match source::ensure_total(&state.http, &source).await {
        Ok(total) => total,
        Err(err) => {
            if !is_client_gone(&err) {
                eprintln!("ytm: proxy open {track_id}: {err}");
            }
            let _ = send_error(socket, "502 Bad Gateway", None);
            return;
        }
    };
    let Some((status, start, end)) = resolve_requested_range(range_header, total) else {
        let _ = send_range_error(socket, total);
        return;
    };
    let headers = response_headers(status, &source.mime, start, end, total);
    if method == "HEAD" {
        let _ = socket.write_all(headers.as_bytes());
        return;
    }
    if total == 0 {
        let _ = socket.write_all(headers.as_bytes());
        return;
    }
    let writer = if start == 0 { state.disk.begin_write(&source.id, source.ext, source.gain_db, total) } else { None };
    let mut sink = ResponseSink { socket, headers: &headers, headers_sent: false, writer };
    if source.head().is_some_and(|head| !head.finished())
        && let Err(err) = sink.send_headers()
    {
        if !is_client_gone(&err) {
            eprintln!("ytm: proxy headers {track_id}: {err}");
        }
        return;
    }
    match stream_track(state, &source, start, end, &mut sink).await {
        Ok(()) => sink.finish_ok(),
        Err(err) => {
            if !is_client_gone(&err) {
                eprintln!("ytm: proxy stream {track_id}: {err}");
            }
            sink.fail();
        }
    }
}

struct ResponseSink<'a> {
    socket: &'a mut TcpStream,
    headers: &'a str,
    headers_sent: bool,
    writer: Option<AudioWriter>,
}

impl ResponseSink<'_> {
    fn send_headers(&mut self) -> Result<()> {
        if self.headers_sent {
            return Ok(());
        }
        self.socket.write_all(self.headers.as_bytes())?;
        self.headers_sent = true;
        Ok(())
    }

    fn deliver(&mut self, offset: u64, data: &[u8]) -> Result<()> {
        self.send_headers()?;
        self.socket.write_all(data)?;
        if let Some(active) = self.writer.as_mut()
            && let Err(err) = active.write(offset, data)
        {
            eprintln!("ytm: audio cache write: {err}");
            self.writer = None;
        }
        Ok(())
    }

    fn finish_ok(&mut self) {
        let _ = self.send_headers();
    }

    fn fail(&mut self) {
        if !self.headers_sent {
            let _ = send_error(self.socket, "502 Bad Gateway", None);
        }
    }
}

async fn stream_track(
    state: &ProxyState,
    source: &Arc<TrackSource>,
    start: u64,
    end: u64,
    sink: &mut ResponseSink<'_>,
) -> Result<()> {
    let mut pos = start;

    if let Some(head) = source.head() {
        let mut changed = head.subscriber();
        while pos <= end && pos < HEAD_CAP {
            let max = ((end - pos + 1) as usize).min(BODY_SLICE);
            let (chunk, finished) = head.read_from(pos, max);
            if !chunk.is_empty() {
                sink.deliver(pos, &chunk)?;
                state.sources.validate_once(source);
                pos += chunk.len() as u64;
                continue;
            }
            if finished || changed.changed().await.is_err() {
                break;
            }
        }
    }

    if pos > end {
        return Ok(());
    }
    stream_upstream(state, source, pos, end, sink).await
}

async fn stream_upstream(
    state: &ProxyState,
    source: &Arc<TrackSource>,
    mut pos: u64,
    end: u64,
    sink: &mut ResponseSink<'_>,
) -> Result<()> {
    let mut chunk_size = FIRST_CHUNK;
    let mut pending: Option<(Lookahead, u64)> = None;
    let mut recoveries = 0usize;

    while pos <= end {
        if let Some((mut look, used_size)) = pending.take() {
            match look.take().await {
                Ok(bytes) if !bytes.is_empty() => {
                    let limit = bytes.len().min((end - pos + 1) as usize);
                    let mut offset = 0;
                    while offset < limit {
                        let take = (limit - offset).min(BODY_SLICE);
                        sink.deliver(pos, &bytes[offset..offset + take])?;
                        state.sources.validate_once(source);
                        pos += take as u64;
                        offset += take;
                    }
                    if pos <= end {
                        spawn_next(state, source, pos, used_size, end, &mut pending);
                    }
                    continue;
                }
                Ok(_) => {
                    eprintln!("ytm: empty prefetched range for {}; retrying from byte {pos}", source.id);
                }
                Err(err) => {
                    if is_client_gone(&err) {
                        return Err(err);
                    }
                    eprintln!(
                        "ytm: prefetch for {} failed at byte {pos} ({err}); retrying on the main stream",
                        source.id
                    );
                }
            }
        }

        let chunk_end = pos.saturating_add(chunk_size - 1).min(end);
        let opened = source::open_chunk_resilient(&state.http, source, pos, chunk_end).await?;
        let next_start = opened.end.saturating_add(1);
        if next_start <= end {
            let next_size = (chunk_size * 2).min(MAX_CHUNK);
            let next_end = next_start.saturating_add(next_size - 1).min(end);
            let look = Lookahead::spawn(state.handle(), &state.http, source, next_start, next_end);
            pending = Some((look, next_size));
        }
        let chunk_last = opened.end.min(end);
        let expected = chunk_last - pos + 1;
        let mut received = 0u64;
        let mut response = opened.response;
        let mut body_error = None;
        while received < expected {
            match response.chunk().await {
                Ok(Some(bytes)) => {
                    if bytes.is_empty() {
                        continue;
                    }
                    let allowed = (expected - received) as usize;
                    let take = bytes.len().min(allowed);
                    sink.deliver(pos, &bytes[..take])?;
                    state.sources.validate_once(source);
                    pos += take as u64;
                    received += take as u64;
                    if take < bytes.len() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    body_error = Some(Error::from(err));
                    break;
                }
            }
        }
        if received < expected {
            pending = None;
            recoveries += 1;
            if let Some(err) = body_error {
                eprintln!("ytm: upstream body for {} ended at byte {pos}: {err}", source.id);
            }
            if recoveries > STREAM_RECOVERIES {
                return Err(Error::NoStream(format!(
                    "upstream for {} ended early at byte {pos} of range ending {end}",
                    source.id
                )));
            }
            tokio::time::sleep(RECOVERY_BACKOFF).await;
            continue;
        }
        chunk_size = (chunk_size * 2).min(MAX_CHUNK);
    }
    Ok(())
}

fn spawn_next(
    state: &ProxyState,
    source: &Arc<TrackSource>,
    next_start: u64,
    used_size: u64,
    end: u64,
    pending: &mut Option<(Lookahead, u64)>,
) {
    if next_start > end {
        return;
    }
    let next_size = (used_size * 2).min(MAX_CHUNK);
    let next_end = next_start.saturating_add(next_size - 1).min(end);
    let look = Lookahead::spawn(state.handle(), &state.http, source, next_start, next_end);
    *pending = Some((look, next_size));
}

struct Lookahead {
    handle: Option<JoinHandle<Result<Vec<u8>>>>,
}

impl Lookahead {
    fn spawn(rt: &Handle, http: &reqwest::Client, source: &Arc<TrackSource>, start: u64, end: u64) -> Self {
        let http = http.clone();
        let source = Arc::clone(source);
        let handle = rt.spawn(async move { read_range_resilient(&http, &source, start, end).await });
        Self { handle: Some(handle) }
    }

    async fn take(&mut self) -> Result<Vec<u8>> {
        let Some(handle) = self.handle.take() else {
            return Err(invalid_data("missing prefetched chunk"));
        };
        match handle.await {
            Ok(result) => result,
            Err(err) if err.is_cancelled() => {
                Err(std::io::Error::new(std::io::ErrorKind::ConnectionAborted, "prefetch cancelled").into())
            }
            Err(err) => Err(Error::NoStream(format!("prefetch failed: {err}"))),
        }
    }
}

impl Drop for Lookahead {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take() {
            handle.abort();
        }
    }
}

async fn read_range_resilient(
    http: &reqwest::Client,
    source: &Arc<TrackSource>,
    start: u64,
    end: u64,
) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    let mut pos = start;
    let mut recoveries = 0usize;
    while pos <= end {
        let opened = source::open_chunk_resilient(http, source, pos, end).await?;
        let chunk_last = opened.end.min(end);
        let expected = chunk_last - pos + 1;
        let mut received = 0u64;
        let mut response = opened.response;
        while received < expected {
            match response.chunk().await {
                Ok(Some(chunk)) => {
                    if chunk.is_empty() {
                        continue;
                    }
                    let take = chunk.len().min((expected - received) as usize);
                    bytes.extend_from_slice(&chunk[..take]);
                    received += take as u64;
                    pos += take as u64;
                    if take < chunk.len() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    eprintln!("ytm: prefetch body for {} ended at byte {pos}: {err}", source.id);
                    break;
                }
            }
        }
        if received < expected {
            recoveries += 1;
            if recoveries > STREAM_RECOVERIES {
                return Err(Error::NoStream(format!("prefetch for {} ended early at byte {pos}", source.id)));
            }
            tokio::time::sleep(RECOVERY_BACKOFF).await;
        }
    }
    Ok(bytes)
}

fn resolve_requested_range(range_header: Option<&str>, total: u64) -> Option<(u16, u64, u64)> {
    match range_header {
        None => {
            if total == 0 {
                Some((200, 0, 0))
            } else {
                Some((200, 0, total - 1))
            }
        }
        Some(value) => {
            let spec = parse_range_header(value)?;
            let (start, end) = resolve_range(spec, total)?;
            Some((206, start, end))
        }
    }
}

fn response_headers(status: u16, mime: &str, start: u64, end: u64, total: u64) -> String {
    let length = if total == 0 { 0 } else { end - start + 1 };
    let status_line = if status == 206 { "206 Partial Content" } else { "200 OK" };
    let mut headers = format!("HTTP/1.1 {status_line}\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\n");
    if status == 206 {
        headers.push_str(&format!("Content-Range: {}\r\n", format_content_range(start, end, total)));
    }
    headers.push_str(&format!("Content-Length: {length}\r\nConnection: close\r\n\r\n"));
    headers
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RangeSpec {
    From(u64),
    Between(u64, u64),
    Suffix(u64),
}

fn parse_range_header(value: &str) -> Option<RangeSpec> {
    let value = value.trim();
    let prefix = value.get(..6)?;
    if !prefix.eq_ignore_ascii_case("bytes=") {
        return None;
    }
    let rest = value[6..].trim();
    if rest.contains(',') {
        return None;
    }
    let (start, end) = rest.split_once('-')?;
    let (start, end) = (start.trim(), end.trim());
    if start.is_empty() {
        let length: u64 = end.parse().ok()?;
        if length == 0 {
            return None;
        }
        return Some(RangeSpec::Suffix(length));
    }
    let start: u64 = start.parse().ok()?;
    if end.is_empty() {
        return Some(RangeSpec::From(start));
    }
    let end: u64 = end.parse().ok()?;
    if end < start {
        return None;
    }
    Some(RangeSpec::Between(start, end))
}

fn resolve_range(spec: RangeSpec, total: u64) -> Option<(u64, u64)> {
    if total == 0 {
        return None;
    }
    match spec {
        RangeSpec::From(start) if start < total => Some((start, total - 1)),
        RangeSpec::Between(start, end) if start < total => Some((start, end.min(total - 1))),
        RangeSpec::Suffix(length) => {
            let length = length.min(total);
            Some((total - length, total - 1))
        }
        _ => None,
    }
}

fn format_content_range(start: u64, end: u64, total: u64) -> String {
    format!("bytes {start}-{end}/{total}")
}

fn serve_file(
    socket: &mut TcpStream,
    path: &std::path::Path,
    method: &str,
    range_header: Option<&str>,
    total: u64,
    mime: &str,
) -> Result<()> {
    let Some((status, start, end)) = resolve_requested_range(range_header, total) else {
        return send_range_error(socket, total);
    };
    let headers = response_headers(status, mime, start, end, total);
    socket.write_all(headers.as_bytes())?;
    if method == "HEAD" || total == 0 {
        return Ok(());
    }
    let mut file = File::open(path)?;
    file.seek(SeekFrom::Start(start))?;
    let mut remaining = end - start + 1;
    let mut buf = vec![0u8; BODY_SLICE];
    while remaining > 0 {
        let want = (remaining as usize).min(buf.len());
        let read = file.read(&mut buf[..want])?;
        if read == 0 {
            break;
        }
        socket.write_all(&buf[..read])?;
        remaining -= read as u64;
    }
    Ok(())
}

fn mime_for_path(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("m4a") => "audio/mp4",
        _ => "audio/webm",
    }
}

fn send_error(socket: &mut TcpStream, status: &str, extra: Option<&str>) -> Result<()> {
    let mut response = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n");
    if let Some(extra) = extra {
        response.push_str(extra);
    }
    response.push_str("\r\n");
    socket.write_all(response.as_bytes())?;
    Ok(())
}

/// Sends an error and drains a bounded amount, so the client sees it instead of a reset.
fn reject_request(socket: &mut TcpStream, status: &str) -> Result<()> {
    let result = send_error(socket, status, None);
    let _ = socket.shutdown(std::net::Shutdown::Write);
    let _ = socket.set_read_timeout(Some(Duration::from_millis(100)));
    let mut buf = [0u8; 1024];
    let mut drained = 0usize;
    while drained < 64 * 1024 {
        match socket.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(read) => drained += read,
        }
    }
    result
}

fn send_range_error(socket: &mut TcpStream, total: u64) -> Result<()> {
    let extra = format!("Content-Range: bytes */{total}\r\n");
    send_error(socket, "416 Range Not Satisfiable", Some(&extra))
}

fn is_client_gone(err: &Error) -> bool {
    matches!(
        err,
        Error::Io(io)
            if matches!(
                io.kind(),
                std::io::ErrorKind::BrokenPipe
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::ConnectionAborted
                    | std::io::ErrorKind::NotConnected
                    | std::io::ErrorKind::UnexpectedEof
            )
    )
}

fn invalid_data(message: &str) -> Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::time::{Duration, Instant};

    #[test]
    fn parses_range_headers() {
        assert_eq!(parse_range_header("bytes=0-"), Some(RangeSpec::From(0)));
        assert_eq!(parse_range_header("bytes=100-199"), Some(RangeSpec::Between(100, 199)));
        assert_eq!(parse_range_header("bytes=-50"), Some(RangeSpec::Suffix(50)));
        assert_eq!(parse_range_header("BYTES= 5 - 9 "), Some(RangeSpec::Between(5, 9)));
        assert_eq!(parse_range_header("bytes=9-5"), None);
        assert_eq!(parse_range_header("bytes=0-1,4-5"), None);
        assert_eq!(parse_range_header("bytes=-0"), None);
        assert_eq!(parse_range_header("bytes=abc-"), None);
        assert_eq!(parse_range_header("items=0-5"), None);
        assert_eq!(parse_range_header(""), None);
    }

    #[test]
    fn resolves_ranges_against_total() {
        assert_eq!(resolve_range(RangeSpec::From(0), 100), Some((0, 99)));
        assert_eq!(resolve_range(RangeSpec::From(100), 100), None);
        assert_eq!(resolve_range(RangeSpec::Between(10, 500), 100), Some((10, 99)));
        assert_eq!(resolve_range(RangeSpec::Between(100, 120), 100), None);
        assert_eq!(resolve_range(RangeSpec::Suffix(10), 100), Some((90, 99)));
        assert_eq!(resolve_range(RangeSpec::Suffix(500), 100), Some((0, 99)));
        assert_eq!(resolve_range(RangeSpec::From(0), 0), None);
    }

    #[test]
    fn formats_content_ranges() {
        assert_eq!(format_content_range(0, 99, 1000), "bytes 0-99/1000");
        assert_eq!(format_content_range(1000, 1999, 10000), "bytes 1000-1999/10000");
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("ytm-proxy-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fake_upstream(data: Arc<Vec<u8>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let data = Arc::clone(&data);
                thread::spawn(move || serve_fake(socket, data));
            }
        });
        format!("http://{addr}/videoplayback")
    }

    fn serve_fake(mut socket: TcpStream, data: Arc<Vec<u8>>) {
        let mut reader = BufReader::new(socket.try_clone().unwrap());
        let mut request_line = String::new();
        if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
            return;
        }
        let mut range = None;
        loop {
            let mut line = String::new();
            if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                break;
            }
            if let Some((name, value)) = line.split_once(':')
                && name.eq_ignore_ascii_case("range")
            {
                range = Some(value.trim().to_owned());
            }
        }
        write_full_range(&mut socket, &data, range.as_deref());
    }

    fn write_full_range(socket: &mut TcpStream, data: &[u8], range: Option<&str>) {
        let total = data.len() as u64;
        let (start, end) = match range.and_then(parse_range_header) {
            Some(spec) => resolve_range(spec, total).unwrap_or((0, total - 1)),
            None => (0, total - 1),
        };
        let body = &data[start as usize..=end as usize];
        let headers = format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Range: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            format_content_range(start, end, total),
            body.len()
        );
        let _ = socket.write_all(headers.as_bytes());
        let _ = socket.write_all(body);
        let _ = socket.flush();
    }

    fn write_403(socket: &mut TcpStream) {
        let _ = socket.write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        let _ = socket.flush();
    }

    fn fake_upstream_custom(
        data: Arc<Vec<u8>>,
        handler: impl Fn(&mut TcpStream, Option<&str>, &Arc<Vec<u8>>) + Send + Sync + 'static,
    ) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handler = Arc::new(handler);
        thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let data = Arc::clone(&data);
                let handler = Arc::clone(&handler);
                thread::spawn(move || {
                    let mut socket = socket;
                    let mut reader = BufReader::new(socket.try_clone().unwrap());
                    let mut request_line = String::new();
                    if reader.read_line(&mut request_line).unwrap_or(0) == 0 {
                        return;
                    }
                    let mut range = None;
                    loop {
                        let mut line = String::new();
                        if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                            break;
                        }
                        if let Some((name, value)) = line.split_once(':')
                            && name.eq_ignore_ascii_case("range")
                        {
                            range = Some(value.trim().to_owned());
                        }
                    }
                    handler(&mut socket, range.as_deref(), &data);
                });
            }
        });
        format!("http://{addr}/videoplayback")
    }

    struct TestServer {
        _dir: std::path::PathBuf,
        disk: Arc<DiskCache>,
        sources: Arc<SourceRegistry>,
        proxy: Proxy,
        _runtime: tokio::runtime::Runtime,
    }

    impl TestServer {
        fn new(name: &str) -> Self {
            Self::with_http(name, reqwest::Client::new())
        }

        fn with_http(name: &str, http: reqwest::Client) -> Self {
            let dir = temp_dir(name);
            let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
            let disk =
                Arc::new(DiskCache::new(runtime.handle().clone(), http.clone(), dir.join("urls"), dir.join("audio")));
            let sources = Arc::new(SourceRegistry::new(runtime.handle().clone(), http.clone()));
            let proxy = Proxy::new(http, Arc::clone(&sources), Arc::clone(&disk));
            Self { _dir: dir, disk, sources, proxy, _runtime: runtime }
        }

        fn set_refresher(
            &self,
            refresher: impl Fn(&str, source::RefreshReason) -> std::result::Result<crate::Stream, String>
            + Send
            + Sync
            + 'static,
        ) {
            self.sources.set_refresher(Arc::new(refresher));
        }

        fn register(&self, upstream: &str, track_id: &str, clen: Option<u64>) -> String {
            let size = clen.map_or(String::new(), |size| format!("&clen={size}"));
            let url = format!("{upstream}?mime=audio%2Fwebm{size}");
            let stream = crate::Stream {
                url,
                user_agent: Some("agent".into()),
                gain_db: -1.5,
                expires: Instant::now() + Duration::from_secs(60),
            };
            self.sources.ensure(track_id, &stream);
            self.proxy.url_for(track_id).unwrap()
        }

        fn wait_for_head(&self, track_id: &str) {
            let deadline = Instant::now() + Duration::from_secs(5);
            while !self.sources.get(track_id).unwrap().head().unwrap().finished() {
                assert!(Instant::now() < deadline, "head preload did not finish");
                thread::sleep(Duration::from_millis(5));
            }
        }
    }

    impl Drop for TestServer {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self._dir);
        }
    }

    fn raw_get(url: &str, range: Option<&str>) -> (u16, HashMap<String, String>, Vec<u8>) {
        let without_scheme = url.strip_prefix("http://").unwrap();
        let (addr, path) = without_scheme.split_once('/').unwrap();
        let mut socket = TcpStream::connect(addr).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(15))).unwrap();
        let mut request = format!("GET /{path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
        if let Some(range) = range {
            request.push_str(&format!("Range: {range}\r\n"));
        }
        request.push_str("\r\n");
        socket.write_all(request.as_bytes()).unwrap();
        let mut response = Vec::new();
        socket.read_to_end(&mut response).unwrap();
        let split = response.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&response[..split]);
        let mut lines = head.lines();
        let status = lines.next().unwrap().split_whitespace().nth(1).unwrap().parse().unwrap();
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_owned());
            }
        }
        (status, headers, response[split + 4..].to_vec())
    }

    fn pattern(len: usize) -> Arc<Vec<u8>> {
        Arc::new((0..len).map(|index| (index % 251) as u8).collect())
    }

    #[test]
    fn proxy_serves_seek_range_byte_exact() {
        let data = pattern(1_500_000);
        let upstream = fake_upstream(Arc::clone(&data));
        let server = TestServer::new("seek");
        let url = server.register(&upstream, "track-seek", Some(data.len() as u64));
        let (status, headers, body) = raw_get(&url, Some("bytes=1000000-1000099"));
        assert_eq!(status, 206);
        assert_eq!(body, data[1_000_000..1_000_100]);
        assert_eq!(headers.get("content-range").map(String::as_str), Some("bytes 1000000-1000099/1500000"));
        assert_eq!(headers.get("content-length").map(String::as_str), Some("100"));
        assert_eq!(headers.get("content-type").map(String::as_str), Some("audio/webm"));
        assert_eq!(headers.get("accept-ranges").map(String::as_str), Some("bytes"));
    }

    #[test]
    fn proxy_serves_head_bytes_from_memory() {
        let data = pattern(1_500_000);
        let upstream = fake_upstream(Arc::clone(&data));
        let server = TestServer::new("head");
        let url = server.register(&upstream, "track-head", Some(data.len() as u64));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !server.sources.get("track-head").unwrap().head().unwrap().finished() {
            assert!(Instant::now() < deadline, "head preload did not finish");
            thread::sleep(Duration::from_millis(5));
        }
        let (status, headers, body) = raw_get(&url, Some("bytes=1000-1999"));
        assert_eq!(status, 206);
        assert_eq!(body, data[1000..2000]);
        assert_eq!(headers.get("content-range").map(String::as_str), Some("bytes 1000-1999/1500000"));
    }

    #[test]
    fn proxy_falls_back_to_content_range_total() {
        let data = pattern(1_500_000);
        let upstream = fake_upstream(Arc::clone(&data));
        let server = TestServer::new("fallback-total");
        let url = server.register(&upstream, "track-fallback", None);
        let (status, headers, body) = raw_get(&url, Some("bytes=1000000-1000099"));
        assert_eq!(status, 206);
        assert_eq!(body, data[1_000_000..1_000_100]);
        assert_eq!(headers.get("content-range").map(String::as_str), Some("bytes 1000000-1000099/1500000"));
    }

    #[test]
    fn full_proxy_read_writes_through_to_audio_cache() {
        let data = pattern(1_500_000);
        let upstream = fake_upstream(Arc::clone(&data));
        let server = TestServer::new("write-through");
        let url = server.register(&upstream, "track-full", Some(data.len() as u64));
        let (status, headers, body) = raw_get(&url, Some("bytes=0-"));
        assert_eq!(status, 206);
        assert_eq!(headers.get("content-length").map(String::as_str), Some("1500000"));
        assert_eq!(body, *data);
        let cached = server.disk.audio_file("track-full").expect("write-through should finalize the file");
        assert_eq!(std::fs::read(&cached).unwrap(), *data);
        assert_eq!(cached.extension().and_then(|ext| ext.to_str()), Some("webm"));
        let sidecar = cached.with_extension("json");
        let text = std::fs::read_to_string(sidecar).unwrap();
        assert!(text.contains("-1.5"));
    }

    #[test]
    fn proxy_returns_416_for_unsatisfiable_range() {
        let data = pattern(1000);
        let upstream = fake_upstream(Arc::clone(&data));
        let server = TestServer::new("416");
        let url = server.register(&upstream, "track-416", Some(data.len() as u64));
        let (status, headers, body) = raw_get(&url, Some("bytes=5000-6000"));
        assert_eq!(status, 416);
        assert!(body.is_empty());
        assert_eq!(headers.get("content-range").map(String::as_str), Some("bytes */1000"));
    }

    #[test]
    fn concurrent_writer_claim_prevents_duplicate_cache_writes() {
        let server = TestServer::new("claim");
        let first = server.disk.begin_write("same-track", "webm", 0.0, 10);
        assert!(first.is_some());
        assert!(server.disk.begin_write("same-track", "webm", 0.0, 10).is_none());
        drop(first);
        let second = server.disk.begin_write("same-track", "webm", 0.0, 10);
        assert!(second.is_some());
        assert!(server.disk.is_download_active("same-track"));
        drop(second);
        assert!(!server.disk.is_download_active("same-track"));
    }

    fn addr_of(url: &str) -> String {
        url.strip_prefix("http://").unwrap().split_once('/').unwrap().0.to_owned()
    }

    fn raw_status(addr: &str, request: &[u8]) -> u16 {
        let mut socket = TcpStream::connect(addr).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        socket.write_all(request).unwrap();
        let mut response = Vec::new();
        socket.read_to_end(&mut response).unwrap();
        let head = String::from_utf8_lossy(&response);
        head.lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())
            .unwrap_or(0)
    }

    #[test]
    fn proxy_requires_the_random_path_token() {
        let data = pattern(1000);
        let upstream = fake_upstream(Arc::clone(&data));
        let server = TestServer::new("token");
        let url = server.register(&upstream, "track-token", Some(data.len() as u64));
        let addr = addr_of(&url);
        let rest = url.strip_prefix(&format!("http://{addr}/")).unwrap();
        let (token, track) = rest.split_once('/').unwrap();
        assert_eq!(track, "track-token");
        assert_eq!(token.len(), TOKEN_LENGTH);
        assert!(token.bytes().all(|byte| TOKEN_ALPHABET.contains(&byte)));

        let (status, _, _) = raw_get(&format!("http://{addr}/track-token"), Some("bytes=0-99"));
        assert_eq!(status, 404);
        let (status, _, _) = raw_get(&format!("http://{addr}/wrong-token/track-token"), Some("bytes=0-99"));
        assert_eq!(status, 404);
        let (status, _, _) = raw_get(&format!("http://{addr}/{token}/track-token/extra"), Some("bytes=0-99"));
        assert_eq!(status, 404);
        let (status, _, body) = raw_get(&url, Some("bytes=0-99"));
        assert_eq!(status, 206);
        assert_eq!(body, data[0..100]);
    }

    #[test]
    fn proxy_rejects_oversized_request_lines_and_headers() {
        let server = TestServer::new("oversized");
        let url = server.proxy.url_for("track").unwrap();
        let addr = addr_of(&url);

        let mut long_line = b"GET /".to_vec();
        long_line.extend(std::iter::repeat_n(b'a', MAX_REQUEST_LINE + 100));
        long_line.extend_from_slice(b" HTTP/1.1\r\n\r\n");
        assert_eq!(raw_status(&addr, &long_line), 431);

        let mut long_header = b"GET / HTTP/1.1\r\nX-Big: ".to_vec();
        long_header.extend(std::iter::repeat_n(b'b', MAX_HEADER_LINE + 100));
        long_header.extend_from_slice(b"\r\n\r\n");
        assert_eq!(raw_status(&addr, &long_header), 431);

        let mut many_headers = b"GET / HTTP/1.1\r\n".to_vec();
        for index in 0..MAX_HEADERS + 10 {
            many_headers.extend_from_slice(format!("X-{index}: value\r\n").as_bytes());
        }
        many_headers.extend_from_slice(b"\r\n");
        assert_eq!(raw_status(&addr, &many_headers), 431);

        let mut many_bytes = b"GET / HTTP/1.1\r\n".to_vec();
        let value = "c".repeat(1024);
        for index in 0..20 {
            many_bytes.extend_from_slice(format!("X-{index}: {value}\r\n").as_bytes());
        }
        many_bytes.extend_from_slice(b"\r\n");
        assert_eq!(raw_status(&addr, &many_bytes), 431);
    }

    #[test]
    fn proxy_rejects_connections_beyond_the_cap() {
        let server = TestServer::new("conn-cap");
        let url = server.proxy.url_for("track-cap").unwrap();
        let addr = addr_of(&url);
        let mut idle = Vec::new();
        for _ in 0..MAX_CONNECTIONS {
            let mut socket = TcpStream::connect(&addr).unwrap();
            socket.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            socket.write_all(b"GET /").unwrap();
            idle.push(socket);
        }
        thread::sleep(Duration::from_millis(100));
        let (status, _, _) = raw_get(&url, None);
        assert_eq!(status, 503);
        drop(idle);
    }

    fn write_truncated_body(socket: &mut TcpStream, data: &[u8], range: Option<&str>, sent: usize, stall: bool) {
        let total = data.len() as u64;
        let (start, end) = match range.and_then(parse_range_header) {
            Some(spec) => resolve_range(spec, total).unwrap_or((0, total - 1)),
            None => (0, total - 1),
        };
        let body = &data[start as usize..=end as usize];
        let headers = format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Range: {}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            format_content_range(start, end, total),
            body.len()
        );
        let _ = socket.write_all(headers.as_bytes());
        let _ = socket.write_all(&body[..sent.min(body.len())]);
        let _ = socket.flush();
        if stall {
            thread::sleep(Duration::from_millis(1200));
        }
    }

    fn range_start(range: Option<&str>, total: u64) -> u64 {
        range.and_then(parse_range_header).and_then(|spec| resolve_range(spec, total)).map_or(0, |(start, _)| start)
    }

    #[test]
    fn proxy_refreshes_a_stale_url_and_delivers_the_whole_body() {
        let data = pattern(2_500_000);
        let stale = fake_upstream_custom(Arc::clone(&data), |socket, range, data| {
            let start = range_start(range, data.len() as u64);
            if start == 0 {
                write_full_range(socket, data, range);
            } else {
                write_403(socket);
            }
        });
        let fresh = fake_upstream(Arc::clone(&data));
        let server = TestServer::new("refresh-stale");
        let refreshes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&refreshes);
        let len = data.len() as u64;
        server.set_refresher(move |_track_id, _| {
            count.fetch_add(1, Ordering::SeqCst);
            Ok(crate::Stream {
                url: format!("{fresh}?mime=audio%2Fwebm&clen={len}"),
                user_agent: Some("agent".into()),
                gain_db: -1.5,
                expires: Instant::now() + Duration::from_secs(60),
            })
        });
        let url = server.register(&stale, "track-stale", Some(len));
        server.wait_for_head("track-stale");
        let (status, headers, body) = raw_get(&url, Some("bytes=0-"));
        assert_eq!(status, 206);
        assert_eq!(headers.get("content-length").and_then(|v| v.parse::<u64>().ok()), Some(len));
        assert_eq!(body.len() as u64, len);
        assert_eq!(body, *data);
        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn proxy_stops_retrying_when_refresh_keeps_failing() {
        let data = pattern(1_000_000);
        let upstream = fake_upstream_custom(Arc::clone(&data), |socket, _, _| write_403(socket));
        let server = TestServer::new("bounded-retry");
        let refreshes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let count = Arc::clone(&refreshes);
        server.set_refresher(move |_, _| {
            count.fetch_add(1, Ordering::SeqCst);
            Err("no fresh URL".into())
        });
        let url = server.register(&upstream, "track-bounded", Some(data.len() as u64));
        server.wait_for_head("track-bounded");
        let started = Instant::now();
        let (status, _, body) = raw_get(&url, Some("bytes=0-"));
        assert_eq!(status, 502);
        assert!(body.is_empty());
        assert_eq!(refreshes.load(Ordering::SeqCst), 4);
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn proxy_retries_a_stalled_body_without_truncating_the_response() {
        let data = pattern(5_000_000);
        let stalled = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&stalled);
        let upstream = fake_upstream_custom(Arc::clone(&data), move |socket, range, data| {
            let start = range_start(range, data.len() as u64);
            if start == HEAD_CAP && !flag.swap(true, Ordering::SeqCst) {
                write_truncated_body(socket, data, range, 64 * 1024, true);
            } else {
                write_full_range(socket, data, range);
            }
        });
        let http = crate::client::http_client_with(Duration::from_secs(1), Duration::from_millis(150));
        let server = TestServer::with_http("stall-body", http);
        let url = server.register(&upstream, "track-stall", Some(data.len() as u64));
        server.wait_for_head("track-stall");
        let (status, headers, body) = raw_get(&url, Some("bytes=0-"));
        assert_eq!(status, 206);
        assert_eq!(headers.get("content-length").and_then(|v| v.parse::<u64>().ok()), Some(data.len() as u64));
        assert_eq!(body.len(), data.len());
        assert_eq!(body, *data);
    }

    fn raw_get_headers(url: &str, range: Option<&str>) -> (u16, Duration) {
        let without_scheme = url.strip_prefix("http://").unwrap();
        let (addr, path) = without_scheme.split_once('/').unwrap();
        let mut socket = TcpStream::connect(addr).unwrap();
        socket.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut request = format!("GET /{path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n");
        if let Some(range) = range {
            request.push_str(&format!("Range: {range}\r\n"));
        }
        request.push_str("\r\n");
        let started = Instant::now();
        socket.write_all(request.as_bytes()).unwrap();
        let mut response = Vec::new();
        let mut byte = [0u8; 1];
        while !response.windows(4).any(|w| w == b"\r\n\r\n") {
            match socket.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => response.push(byte[0]),
                Err(err) => panic!("reading proxy headers: {err}"),
            }
        }
        let elapsed = started.elapsed();
        let head = String::from_utf8_lossy(&response);
        let status = head
            .lines()
            .next()
            .and_then(|line| line.split_whitespace().nth(1))
            .and_then(|code| code.parse().ok())
            .unwrap_or(0);
        (status, elapsed)
    }

    #[test]
    fn proxy_sends_headers_immediately_without_a_probe_request() {
        let data = pattern(2_000_000);
        let requests = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&requests);
        let gate = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
        let wait_gate = Arc::clone(&gate);
        let upstream = fake_upstream_custom(Arc::clone(&data), move |_socket, _range, _data| {
            count.fetch_add(1, Ordering::SeqCst);
            let (lock, ready) = &*wait_gate;
            let open = lock.lock().unwrap();
            let _ = ready.wait_timeout_while(open, Duration::from_secs(3), |open| !*open);
        });
        let server = TestServer::new("latency-header");
        let url = server.register(&upstream, "track-latency", Some(data.len() as u64));
        let deadline = Instant::now() + Duration::from_secs(2);
        while requests.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "head preload did not start");
            thread::sleep(Duration::from_millis(5));
        }
        let (status, elapsed) = raw_get_headers(&url, Some("bytes=0-"));
        assert_eq!(status, 206);
        assert!(elapsed < Duration::from_millis(150), "proxy headers took {elapsed:?}");
        assert_eq!(requests.load(Ordering::SeqCst), 1, "no extra upstream requests before headers");
        let (lock, ready) = &*gate;
        *lock.lock().unwrap() = true;
        ready.notify_all();
    }

    #[test]
    fn audio_client_requests_identity_and_does_not_decompress() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let seen = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&seen);
        let server = thread::spawn(move || {
            let (mut socket, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(socket.try_clone().unwrap());
            let mut request = String::new();
            while reader.read_line(&mut request).unwrap_or(0) > 0 {
                if request.to_ascii_lowercase().contains("accept-encoding: identity") {
                    flag.store(true, Ordering::SeqCst);
                }
                if request == "\r\n" {
                    break;
                }
                request.clear();
            }
            let body = [0x1f, 0x8b, 0x08, 0x00];
            let headers = "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-3/4\r\nContent-Length: 4\r\nContent-Encoding: gzip\r\nConnection: close\r\n\r\n";
            socket.write_all(headers.as_bytes()).unwrap();
            socket.write_all(&body).unwrap();
            body
        });
        let http = crate::stream::audio_http_client_with(Duration::from_secs(1), Duration::from_secs(1));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let body = runtime.block_on(async {
            let mut response = http
                .get(format!("http://{addr}/audio"))
                .header(reqwest::header::RANGE, "bytes=0-3")
                .send()
                .await
                .unwrap();
            assert_eq!(response.status(), reqwest::StatusCode::PARTIAL_CONTENT);
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.unwrap() {
                bytes.extend_from_slice(&chunk);
            }
            bytes
        });
        let expected = server.join().unwrap();
        assert!(seen.load(Ordering::SeqCst), "audio request must ask for identity encoding");
        assert_eq!(body, expected);
    }

    #[test]
    fn background_probe_refreshes_a_url_that_refuses_its_last_byte() {
        let data = pattern(1_500_000);
        let len = data.len() as u64;
        let stale = fake_upstream_custom(Arc::clone(&data), move |socket, range, data| {
            if range_start(range, data.len() as u64) == len - 1 {
                write_403(socket);
            } else {
                write_full_range(socket, data, range);
            }
        });
        let fresh = fake_upstream(Arc::clone(&data));
        let server = TestServer::new("background-probe");
        let refreshes = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&refreshes);
        let fresh_url = format!("{fresh}?mime=audio%2Fwebm&clen={len}");
        let returned = fresh_url.clone();
        server.set_refresher(move |_, reason| {
            assert_eq!(reason, source::RefreshReason::ProbeFailed);
            count.fetch_add(1, Ordering::SeqCst);
            Ok(crate::Stream {
                url: returned.clone(),
                user_agent: Some("agent".into()),
                gain_db: -1.5,
                expires: Instant::now() + Duration::from_secs(60),
            })
        });
        let url = server.register(&stale, "track-probe", Some(len));
        let (status, _, body) = raw_get(&url, Some("bytes=0-"));
        assert_eq!(status, 206);
        assert_eq!(body, *data);
        let deadline = Instant::now() + Duration::from_secs(2);
        while refreshes.load(Ordering::SeqCst) == 0 {
            assert!(Instant::now() < deadline, "background probe did not refresh the URL");
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(refreshes.load(Ordering::SeqCst), 1);
        let source = server.sources.get("track-probe").unwrap();
        assert_eq!(source.url(), fresh_url);
    }

    #[test]
    fn proxy_retries_an_early_closed_body_without_truncating_the_response() {
        let data = pattern(5_000_000);
        let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let flag = Arc::clone(&closed);
        let upstream = fake_upstream_custom(Arc::clone(&data), move |socket, range, data| {
            let start = range_start(range, data.len() as u64);
            if start == HEAD_CAP && !flag.swap(true, Ordering::SeqCst) {
                write_truncated_body(socket, data, range, 64 * 1024, false);
            } else {
                write_full_range(socket, data, range);
            }
        });
        let server = TestServer::new("early-close");
        let url = server.register(&upstream, "track-close", Some(data.len() as u64));
        server.wait_for_head("track-close");
        let (status, headers, body) = raw_get(&url, Some("bytes=0-"));
        assert_eq!(status, 206);
        assert_eq!(headers.get("content-length").and_then(|v| v.parse::<u64>().ok()), Some(data.len() as u64));
        assert_eq!(body.len(), data.len());
        assert_eq!(body, *data);
    }
}
