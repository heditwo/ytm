//! A loopback HTTP server that mpv reads from instead of googlevideo directly.
//!
//! Each request is independent and closed after its response. Ranges come from the track's disk
//! file, its in-memory head, or hedged upstream fetches streamed to the client as they arrive.
//! A sequential read from byte 0 is written through to the audio cache.

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::sync::{Arc, OnceLock};
use std::thread;

use tokio::runtime::{Handle, Runtime};
use tokio::task::JoinHandle;

use super::disk_cache::{AudioWriter, DiskCache};
use super::source::{self, HEAD_CAP, SourceRegistry, TrackSource};
use crate::{Error, Result};

const FIRST_CHUNK: u64 = 1024 * 1024;
const MAX_CHUNK: u64 = 4 * 1024 * 1024;
const BODY_SLICE: usize = 64 * 1024;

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
}

impl ProxyState {
    fn handle(&self) -> &Handle {
        self.handle.get().expect("proxy server is bound")
    }
}

impl Proxy {
    pub(crate) fn new(http: reqwest::Client, sources: Arc<SourceRegistry>, disk: Arc<DiskCache>) -> Self {
        Self {
            state: Arc::new(ProxyState { runtime: OnceLock::new(), handle: OnceLock::new(), http, sources, disk }),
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
        Ok(format!("http://{addr}/{track_id}"))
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
                let Ok(socket) = socket else {
                    thread::sleep(std::time::Duration::from_millis(10));
                    continue;
                };
                let state = Arc::clone(&state);
                let _ = thread::Builder::new().name("ytm-proxy-conn".into()).spawn(move || {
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

fn handle_connection(socket: TcpStream, state: Arc<ProxyState>) -> Result<()> {
    socket.set_nodelay(true).ok();
    let mut reader = BufReader::new(socket);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_owned();
    let target = parts.next().unwrap_or("").to_owned();
    let mut range_header = None;
    loop {
        let mut line = String::new();
        let read = reader.read_line(&mut line)?;
        if read == 0 || line == "\r\n" || line == "\n" {
            break;
        }
        if line.len() > 8192 {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("range")
        {
            range_header = Some(value.trim().to_owned());
        }
    }
    let mut socket = reader.into_inner();
    if method != "GET" && method != "HEAD" {
        return send_error(&mut socket, "405 Method Not Allowed", None);
    }
    let track_id = target.split(['/', '?']).find(|part| !part.is_empty()).unwrap_or("");
    if track_id.is_empty() {
        return send_error(&mut socket, "404 Not Found", None);
    }
    state.handle().block_on(serve_connection(&state, &method, track_id, range_header.as_deref(), &mut socket));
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
                eprintln!("ytm: proxy could not open {track_id}: {err}");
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
    match stream_track(state, &source, start, end, &mut sink).await {
        Ok(()) => sink.finish_ok(),
        Err(err) => {
            if !is_client_gone(&err) {
                eprintln!("ytm: proxy stream failed for {track_id}: {err}");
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
    fn deliver(&mut self, offset: u64, data: &[u8]) -> Result<()> {
        if !self.headers_sent {
            self.socket.write_all(self.headers.as_bytes())?;
            self.headers_sent = true;
        }
        self.socket.write_all(data)?;
        if let Some(active) = self.writer.as_mut()
            && let Err(err) = active.write(offset, data)
        {
            eprintln!("ytm: audio cache write failed: {err}");
            self.writer = None;
        }
        Ok(())
    }

    fn finish_ok(&mut self) {
        if !self.headers_sent {
            let _ = self.socket.write_all(self.headers.as_bytes());
        }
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

    while pos <= end {
        if let Some((mut look, used_size)) = pending.take() {
            let bytes = look.take().await?;
            if bytes.is_empty() {
                return Err(invalid_data("upstream returned no data"));
            }
            spawn_next(state, source, pos + bytes.len() as u64, used_size, end, &mut pending);
            let limit = bytes.len().min((end - pos + 1) as usize);
            let mut offset = 0;
            while offset < limit {
                let take = (limit - offset).min(BODY_SLICE);
                sink.deliver(pos, &bytes[offset..offset + take])?;
                pos += take as u64;
                offset += take;
            }
            continue;
        }

        let chunk_end = (pos + chunk_size - 1).min(end);
        let opened = source::open_chunk(&state.http, source, pos, chunk_end).await?;
        if opened.start != pos {
            return Err(invalid_data("upstream range started at another offset"));
        }
        let next_start = opened.end + 1;
        if next_start <= end {
            let next_size = (chunk_size * 2).min(MAX_CHUNK);
            let next_end = (next_start + next_size - 1).min(end);
            let look = Lookahead::spawn(state.handle(), &state.http, source, next_start, next_end);
            pending = Some((look, next_size));
        }
        let expected = opened.end - opened.start + 1;
        let mut received = 0u64;
        let mut response = opened.response;
        while received < expected {
            let Some(bytes) = response.chunk().await? else { break };
            if bytes.is_empty() {
                continue;
            }
            let allowed = expected.saturating_sub(received).min(end - pos + 1) as usize;
            let take = bytes.len().min(allowed);
            sink.deliver(pos, &bytes[..take])?;
            pos += take as u64;
            received += take as u64;
            if take < bytes.len() {
                break;
            }
        }
        if received == 0 {
            return Err(invalid_data("upstream returned no data"));
        }
        if received < expected {
            pending = None;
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
    let next_end = (next_start + next_size - 1).min(end);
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
        let handle = rt.spawn(async move {
            let opened = source::open_chunk(&http, &source, start, end).await?;
            if opened.start != start {
                return Err(invalid_data("upstream range started at another offset"));
            }
            read_opened(opened, end - start + 1).await
        });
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
            Err(err) => Err(Error::NoStream(format!("upstream prefetch failed: {err}"))),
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

async fn read_opened(mut opened: source::OpenedChunk, max_len: u64) -> Result<Vec<u8>> {
    let expected = (opened.end - opened.start + 1).min(max_len);
    let mut bytes = Vec::with_capacity(expected as usize);
    while (bytes.len() as u64) < expected {
        let Some(chunk) = opened.response.chunk().await? else { break };
        let take = chunk.len().min((expected - bytes.len() as u64) as usize);
        bytes.extend_from_slice(&chunk[..take]);
        if take < chunk.len() {
            break;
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
        let total = data.len() as u64;
        let (start, end) = match range.as_deref().and_then(parse_range_header) {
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

    struct TestServer {
        _dir: std::path::PathBuf,
        disk: Arc<DiskCache>,
        sources: Arc<SourceRegistry>,
        proxy: Proxy,
        _runtime: tokio::runtime::Runtime,
    }

    impl TestServer {
        fn new(name: &str) -> Self {
            let dir = temp_dir(name);
            let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
            let http = reqwest::Client::new();
            let disk =
                Arc::new(DiskCache::new(runtime.handle().clone(), http.clone(), dir.join("urls"), dir.join("audio")));
            let sources = Arc::new(SourceRegistry::new(runtime.handle().clone(), http.clone()));
            let proxy = Proxy::new(http, Arc::clone(&sources), Arc::clone(&disk));
            Self { _dir: dir, disk, sources, proxy, _runtime: runtime }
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
}
