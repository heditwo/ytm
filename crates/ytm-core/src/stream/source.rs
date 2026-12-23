//! Per-track upstream sources, their in-memory head buffers, and the hedged range fetches.

use std::collections::{HashMap, VecDeque};
use std::hash::Hash;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE};
use tokio::runtime::Handle;
use tokio::sync::watch;
use url::Url;

use super::Stream;
use super::hedge;
use super::innertube;
use crate::{Error, Result};

/// In-memory head buffer cap.
pub(crate) const HEAD_CAP: u64 = 512 * 1024;
pub(crate) const HEAD_TRACKS: usize = 16;
const RANGE_ATTEMPTS: usize = 5;
const RANGE_REFRESHES: usize = 2;
const RETRY_BACKOFF: Duration = Duration::from_millis(150);
const PROBE_ATTEMPTS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RefreshReason {
    ProbeFailed,
    Stale,
}

pub(crate) type Refresher = Arc<dyn Fn(&str, RefreshReason) -> std::result::Result<Stream, String> + Send + Sync>;

pub(crate) struct Head {
    state: Mutex<HeadState>,
    changed: watch::Sender<u64>,
}

struct HeadState {
    data: Vec<u8>,
    finished: bool,
}

impl Head {
    fn new() -> Self {
        let (changed, _) = watch::channel(0);
        Self { state: Mutex::new(HeadState { data: Vec::new(), finished: false }), changed }
    }

    pub(crate) fn append(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        self.state.lock().unwrap().data.extend_from_slice(bytes);
        self.changed.send_modify(|version| *version = version.wrapping_add(1));
    }

    pub(crate) fn finish(&self) {
        self.state.lock().unwrap().finished = true;
        self.changed.send_modify(|version| *version = version.wrapping_add(1));
    }

    pub(crate) fn finished(&self) -> bool {
        self.state.lock().unwrap().finished
    }

    pub(crate) fn subscriber(&self) -> watch::Receiver<u64> {
        self.changed.subscribe()
    }

    /// Copies up to `max` bytes at `offset`; also reports whether preload ended.
    pub(crate) fn read_from(&self, offset: u64, max: usize) -> (Vec<u8>, bool) {
        let state = self.state.lock().unwrap();
        let start = offset as usize;
        let finished = state.finished;
        if start >= state.data.len() {
            return (Vec::new(), finished);
        }
        let end = state.data.len().min(start.saturating_add(max));
        (state.data[start..end].to_vec(), finished)
    }
}

#[derive(Default)]
pub(crate) struct HeadCache {
    entries: HashMap<String, Arc<Head>>,
    order: VecDeque<String>,
}

impl HeadCache {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn put(&mut self, track_id: String, head: Arc<Head>) {
        self.entries.insert(track_id.clone(), head);
        self.touch(&track_id);
        while self.entries.len() > HEAD_TRACKS {
            let Some(oldest) = self.order.pop_front() else { break };
            self.entries.remove(&oldest);
        }
    }

    fn touch(&mut self, track_id: &str) {
        self.order.retain(|id| id != track_id);
        if self.entries.contains_key(track_id) {
            self.order.push_back(track_id.to_owned());
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    fn contains(&self, track_id: &str) -> bool {
        self.entries.contains_key(track_id)
    }
}

pub(crate) struct TrackSource {
    pub(crate) id: String,
    origin_url: Mutex<String>,
    url: Mutex<String>,
    user_agent: Mutex<Option<String>>,
    pub(crate) mime: String,
    pub(crate) ext: &'static str,
    pub(crate) gain_db: f64,
    total: AtomicU64,
    head: Mutex<Weak<Head>>,
    refresher: Option<Refresher>,
    refresh_lock: tokio::sync::Mutex<()>,
    url_epoch: AtomicU64,
    validation_started: AtomicBool,
}

impl TrackSource {
    fn new(track_id: &str, stream: &Stream, refresher: Option<Refresher>) -> Self {
        let mime = mime_from_url(&stream.url);
        let ext = ext_from_mime(&mime);
        let total = clen_from_url(&stream.url).unwrap_or(0);
        Self {
            id: track_id.to_owned(),
            origin_url: Mutex::new(stream.url.clone()),
            url: Mutex::new(stream.url.clone()),
            user_agent: Mutex::new(stream.user_agent.clone()),
            mime,
            ext,
            gain_db: stream.gain_db,
            total: AtomicU64::new(total),
            head: Mutex::new(Weak::new()),
            refresher,
            refresh_lock: tokio::sync::Mutex::new(()),
            url_epoch: AtomicU64::new(0),
            validation_started: AtomicBool::new(false),
        }
    }

    fn matches(&self, stream: &Stream) -> bool {
        *self.origin_url.lock().unwrap() == stream.url
    }

    pub(crate) fn url(&self) -> String {
        self.url.lock().unwrap().clone()
    }

    pub(crate) fn user_agent(&self) -> Option<String> {
        self.user_agent.lock().unwrap().clone()
    }

    fn set_url(&self, url: &str) {
        let mut current = self.url.lock().unwrap();
        if current.as_str() != url {
            *current = url.to_owned();
        }
    }

    pub(crate) fn can_refresh(&self) -> bool {
        self.refresher.is_some()
    }

    pub(crate) fn url_epoch(&self) -> u64 {
        self.url_epoch.load(Ordering::SeqCst)
    }

    pub(crate) fn begin_validation(&self) -> bool {
        !self.validation_started.swap(true, Ordering::SeqCst)
    }

    fn refresh(&self, reason: RefreshReason) -> std::result::Result<(), String> {
        let refresher = self.refresher.as_ref().ok_or_else(|| "no stream resolver".to_owned())?;
        let stream = refresher(&self.id, reason)?;
        *self.origin_url.lock().unwrap() = stream.url.clone();
        self.set_url(&stream.url);
        *self.user_agent.lock().unwrap() = stream.user_agent;
        if let Some(total) = clen_from_url(&stream.url) {
            self.set_total(total);
        }
        self.url_epoch.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    pub(crate) fn total(&self) -> Option<u64> {
        match self.total.load(Ordering::Relaxed) {
            0 => None,
            total => Some(total),
        }
    }

    fn set_total(&self, total: u64) {
        if total > 0 {
            self.total.store(total, Ordering::Relaxed);
        }
    }

    pub(crate) fn head(&self) -> Option<Arc<Head>> {
        self.head.lock().unwrap().upgrade()
    }

    fn set_head(&self, head: &Arc<Head>) {
        *self.head.lock().unwrap() = Arc::downgrade(head);
    }
}

/// One-off source for downloads, without the playback head cache.
pub(crate) fn adhoc_source(track_id: &str, stream: &Stream) -> Arc<TrackSource> {
    Arc::new(TrackSource::new(track_id, stream, None))
}

pub(crate) struct OpenedChunk {
    pub(crate) response: reqwest::Response,
    /// Inclusive range the response actually contains.
    pub(crate) start: u64,
    pub(crate) end: u64,
}

pub(crate) struct PlayedChunk {
    pub(crate) response: hedge::OpenResponse,
    pub(crate) start: u64,
    pub(crate) end: u64,
}

#[derive(Debug)]
pub(crate) struct ChunkError {
    pub(crate) stale_url: bool,
    pub(crate) message: String,
}

impl ChunkError {
    fn temporary(message: impl Into<String>) -> Self {
        Self { stale_url: false, message: message.into() }
    }

    fn from_open(err: hedge::OpenError) -> Self {
        let stale_url = err.status.is_some_and(|code| matches!(code, 400 | 401 | 403 | 404 | 410));
        Self { stale_url, message: err.message }
    }
}

pub(crate) async fn open_chunk(
    http: &reqwest::Client,
    source: &Arc<TrackSource>,
    start: u64,
    end: u64,
) -> Result<OpenedChunk> {
    open_chunk_raw(http, source, start, end).await.map_err(|err| Error::NoStream(err.message))
}

fn clamp_out_of_range(
    source: &Arc<TrackSource>,
    start: u64,
    end: u64,
    status: reqwest::StatusCode,
    headers: &reqwest::header::HeaderMap,
) -> std::result::Result<(u64, u64), ChunkError> {
    let content_range = headers.get(CONTENT_RANGE).and_then(|value| value.to_str().ok()).and_then(parse_content_range);
    let content_length = headers
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());

    if let Some((range_start, range_end, total)) = content_range {
        if range_end < range_start {
            return Err(ChunkError::temporary("upstream returned an inverted content range"));
        }
        if let Some(total) = total {
            source.set_total(total);
        }
        return Ok((range_start, range_end));
    }
    if status == 200 {
        if start != 0 {
            return Err(ChunkError::temporary("upstream ignored the byte range"));
        }
        let total = source.total().or(content_length);
        if let Some(total) = total {
            source.set_total(total);
        }
        let end = total.map_or(end, |total| total.saturating_sub(1).min(end));
        return Ok((0, end));
    }
    if status == 206 {
        let length = content_length.ok_or_else(|| ChunkError::temporary("partial response without a length"))?;
        if length == 0 {
            return Err(ChunkError::temporary("partial response with an empty body"));
        }
        return Ok((start, start + length.saturating_sub(1)));
    }
    Err(ChunkError::temporary("unexpected upstream status"))
}

async fn open_chunk_raw(
    http: &reqwest::Client,
    source: &Arc<TrackSource>,
    start: u64,
    end: u64,
) -> std::result::Result<OpenedChunk, ChunkError> {
    let end = match source.total() {
        Some(total) => end.min(total.saturating_sub(1)),
        None => end,
    };
    if start > end {
        return Err(ChunkError::temporary("empty upstream range"));
    }
    let url = source.url();
    let user_agent = source.user_agent();
    let (response, final_url) = hedge::open_range_detailed(http, &url, user_agent.as_deref(), start, end)
        .await
        .map_err(ChunkError::from_open)?;
    source.set_url(&final_url);
    let (actual_start, actual_end) = clamp_out_of_range(source, start, end, response.status(), response.headers())?;
    Ok(OpenedChunk { response, start: actual_start, end: actual_end })
}

async fn open_chunk_playback_raw(
    http: &reqwest::Client,
    source: &Arc<TrackSource>,
    start: u64,
    end: u64,
) -> std::result::Result<PlayedChunk, ChunkError> {
    let end = match source.total() {
        Some(total) => end.min(total.saturating_sub(1)),
        None => end,
    };
    if start > end {
        return Err(ChunkError::temporary("empty upstream range"));
    }
    let epoch = source.url_epoch();
    let url = source.url();
    let user_agent = source.user_agent();
    let (response, final_url) = hedge::open_range_playback(http, &url, user_agent.as_deref(), start, end)
        .await
        .map_err(ChunkError::from_open)?;
    if source.url_epoch() == epoch {
        source.set_url(&final_url);
    }
    let (actual_start, actual_end) = clamp_out_of_range(source, start, end, response.status(), response.headers())?;
    Ok(PlayedChunk { response, start: actual_start, end: actual_end })
}

/// Opens a range with bounded retries, re-resolving the stream URL on stale-URL errors.
pub(crate) async fn open_chunk_resilient(
    http: &reqwest::Client,
    source: &Arc<TrackSource>,
    start: u64,
    end: u64,
) -> Result<PlayedChunk> {
    let mut last_error: String;
    let mut attempts = 0usize;
    let mut refreshes = 0usize;
    loop {
        attempts += 1;
        let epoch = source.url_epoch();
        let err = match open_chunk_playback_raw(http, source, start, end).await {
            Ok(opened) if opened.start == start && opened.end >= opened.start => return Ok(opened),
            Ok(opened) if opened.start != start => {
                ChunkError::temporary(format!("upstream range started at byte {} instead of {start}", opened.start))
            }
            Ok(_) => ChunkError::temporary("upstream returned an empty range"),
            Err(err) => err,
        };
        let stale = err.stale_url;
        last_error = err.message;
        let should_refresh = (stale || attempts >= 2) && refreshes < RANGE_REFRESHES;
        if should_refresh {
            refreshes += 1;
            match refresh_source(source, epoch, RefreshReason::Stale).await {
                Ok(()) => {
                    eprintln!("ytm: refreshed stream URL for {} after {last_error}", source.id);
                    continue;
                }
                Err(refresh_error) => {
                    eprintln!("ytm: could not refresh stream URL for {}: {refresh_error}", source.id);
                    last_error = format!("{last_error}; refresh failed: {refresh_error}");
                }
            }
        }
        if attempts >= RANGE_ATTEMPTS {
            return Err(Error::NoStream(format!(
                "range {start}-{end} for {} failed after {attempts} attempts: {last_error}",
                source.id
            )));
        }
        tokio::time::sleep(RETRY_BACKOFF).await;
    }
}

async fn refresh_source(
    source: &Arc<TrackSource>,
    expected_epoch: u64,
    reason: RefreshReason,
) -> std::result::Result<(), String> {
    if !source.can_refresh() {
        return Err("no stream resolver".into());
    }
    let _guard = source.refresh_lock.lock().await;
    if source.url_epoch() != expected_epoch {
        return Ok(());
    }
    let source = Arc::clone(source);
    tokio::task::spawn_blocking(move || source.refresh(reason)).await.map_err(|err| format!("refresh task: {err}"))?
}

async fn validate_source(http: &reqwest::Client, source: &Arc<TrackSource>) {
    tokio::time::sleep(Duration::from_millis(50)).await;
    for attempt in 0..PROBE_ATTEMPTS {
        let epoch = source.url_epoch();
        let url = source.url();
        let user_agent = source.user_agent();
        if innertube::probe_stream(http, &url, user_agent.as_deref()).await {
            return;
        }
        if attempt + 1 == PROBE_ATTEMPTS {
            eprintln!("ytm: stream URL for {} failed the range probe", source.id);
            return;
        }
        match refresh_source(source, epoch, RefreshReason::ProbeFailed).await {
            Ok(()) => eprintln!("ytm: refreshed stream URL for {} after range probe failed", source.id),
            Err(err) => {
                eprintln!("ytm: could not refresh stream URL for {} after range probe failed: {err}", source.id);
                return;
            }
        }
    }
}

const SOURCE_TRACKS: usize = 128;

pub(crate) struct LruMap<K: Eq + Hash + Clone, V> {
    entries: HashMap<K, V>,
    order: VecDeque<K>,
    cap: usize,
}

impl<K: Eq + Hash + Clone, V> LruMap<K, V> {
    pub(crate) fn new(cap: usize) -> Self {
        Self { entries: HashMap::new(), order: VecDeque::new(), cap: cap.max(1) }
    }

    #[cfg(test)]
    pub(crate) fn len(&self) -> usize {
        self.entries.len()
    }

    #[cfg(test)]
    pub(crate) fn contains_key(&self, key: &K) -> bool {
        self.entries.contains_key(key)
    }

    pub(crate) fn get(&mut self, key: &K) -> Option<&V> {
        if !self.entries.contains_key(key) {
            return None;
        }
        self.touch(key);
        self.entries.get(key)
    }

    pub(crate) fn get_mut(&mut self, key: &K) -> Option<&mut V> {
        if !self.entries.contains_key(key) {
            return None;
        }
        self.touch(key);
        self.entries.get_mut(key)
    }

    pub(crate) fn insert(&mut self, key: K, value: V) -> Option<V> {
        let previous = self.entries.insert(key.clone(), value);
        self.touch(&key);
        if previous.is_none() {
            while self.entries.len() > self.cap {
                let Some(oldest) = self.order.pop_front() else { break };
                self.entries.remove(&oldest);
            }
        }
        previous
    }

    pub(crate) fn remove(&mut self, key: &K) -> Option<V> {
        let removed = self.entries.remove(key);
        if removed.is_some() {
            self.order.retain(|existing| existing != key);
        }
        removed
    }

    pub(crate) fn retain(&mut self, mut keep: impl FnMut(&K, &V) -> bool) {
        let entries = &mut self.entries;
        entries.retain(|key, value| keep(key, value));
        self.order.retain(|key| entries.contains_key(key));
    }

    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
    }

    fn touch(&mut self, key: &K) {
        self.order.retain(|existing| existing != key);
        self.order.push_back(key.clone());
    }
}

pub(crate) struct SourceRegistry {
    rt: Handle,
    http: reqwest::Client,
    inner: Mutex<RegistryState>,
    refresher: Mutex<Option<Refresher>>,
}

struct RegistryState {
    sources: LruMap<String, Arc<TrackSource>>,
    heads: HeadCache,
}

impl RegistryState {
    fn new() -> Self {
        Self { sources: LruMap::new(SOURCE_TRACKS), heads: HeadCache::new() }
    }
}

impl SourceRegistry {
    pub(crate) fn new(rt: Handle, http: reqwest::Client) -> Self {
        Self { rt, http, inner: Mutex::new(RegistryState::new()), refresher: Mutex::default() }
    }

    pub(crate) fn set_refresher(&self, refresher: Refresher) {
        *self.refresher.lock().unwrap() = Some(refresher);
    }

    /// Source for a resolved stream; starts its head preload.
    pub(crate) fn ensure(&self, track_id: &str, stream: &Stream) -> Arc<TrackSource> {
        let refresher = self.refresher.lock().unwrap().clone();
        let (source, start_preload) = {
            let mut inner = self.inner.lock().unwrap();
            let key = track_id.to_owned();
            if let Some(source) = inner.sources.get(&key).cloned()
                && source.matches(stream)
            {
                if let Some(head) = source.head() {
                    inner.heads.put(track_id.to_owned(), head);
                    return source;
                }
                let head = Arc::new(Head::new());
                source.set_head(&head);
                inner.heads.put(track_id.to_owned(), head);
                (source, true)
            } else {
                let source = Arc::new(TrackSource::new(track_id, stream, refresher));
                let head = Arc::new(Head::new());
                source.set_head(&head);
                inner.sources.insert(key, Arc::clone(&source));
                inner.heads.put(track_id.to_owned(), head);
                (source, true)
            }
        };
        if start_preload {
            self.spawn_preload(Arc::clone(&source));
        }
        source
    }

    pub(crate) fn get(&self, track_id: &str) -> Option<Arc<TrackSource>> {
        let mut inner = self.inner.lock().unwrap();
        inner.sources.get(&track_id.to_owned()).cloned()
    }

    /// Starts the off-path range validation once per source.
    pub(crate) fn validate_once(&self, source: &Arc<TrackSource>) {
        if !source.can_refresh() || !source.begin_validation() {
            return;
        }
        let http = self.http.clone();
        let source = Arc::clone(source);
        self.rt.spawn(async move {
            validate_source(&http, &source).await;
        });
    }

    pub(crate) fn clear(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.sources.clear();
        inner.heads = HeadCache::new();
    }

    fn spawn_preload(&self, source: Arc<TrackSource>) {
        let http = self.http.clone();
        self.rt.spawn(async move {
            let Some(head) = source.head() else { return };
            let Some(total) = source.total() else {
                let target = HEAD_CAP - 1;
                let _ = preload_head(&http, &source, &head, target).await;
                head.finish();
                return;
            };
            if total == 0 {
                head.finish();
                return;
            }
            let target = total.min(HEAD_CAP) - 1;
            let _ = preload_head(&http, &source, &head, target).await;
            head.finish();
        });
    }
}

async fn preload_head(http: &reqwest::Client, source: &Arc<TrackSource>, head: &Arc<Head>, end: u64) -> Result<()> {
    let mut pos = 0u64;
    let mut recoveries = 0usize;
    loop {
        if source.total().is_some_and(|total| pos >= total) {
            break;
        }
        let range_end = match source.total() {
            Some(total) => end.min(total.saturating_sub(1)),
            None => end,
        };
        if pos > range_end {
            break;
        }
        let opened = open_chunk_resilient(http, source, pos, range_end).await?;
        let chunk_end = opened.end.min(range_end);
        let expected = chunk_end - pos + 1;
        let mut response = opened.response;
        let mut received = 0u64;
        while received < expected {
            match response.chunk().await {
                Ok(Some(bytes)) => {
                    if bytes.is_empty() {
                        continue;
                    }
                    let take = bytes.len().min((expected - received) as usize);
                    head.append(&bytes[..take]);
                    received += take as u64;
                    pos += take as u64;
                    if take < bytes.len() {
                        break;
                    }
                }
                Ok(None) => break,
                Err(err) => {
                    eprintln!("ytm: head preload for {} interrupted at byte {pos}: {err}", source.id);
                    break;
                }
            }
        }
        if received < expected {
            recoveries += 1;
            if recoveries > 8 {
                return Err(invalid_data("head preload ended before the requested range"));
            }
        }
    }
    Ok(())
}

/// Total size from the URL, head preload's Content-Range, or a small probe.
pub(crate) async fn ensure_total(http: &reqwest::Client, source: &Arc<TrackSource>) -> Result<u64> {
    if let Some(total) = source.total() {
        return Ok(total);
    }
    if let Some(head) = source.head() {
        let mut changed = head.subscriber();
        loop {
            if let Some(total) = source.total() {
                return Ok(total);
            }
            if head.finished() {
                break;
            }
            if changed.changed().await.is_err() {
                break;
            }
        }
    }
    if let Some(total) = source.total() {
        return Ok(total);
    }
    let opened = open_chunk_resilient(http, source, 0, 0).await?;
    drop(opened);
    source.total().ok_or_else(|| invalid_data("no total size from upstream"))
}

fn parse_content_range(value: &str) -> Option<(u64, u64, Option<u64>)> {
    let value = value.trim();
    let rest = value.strip_prefix("bytes ").or_else(|| value.strip_prefix("BYTES "))?;
    let (range, total) = rest.split_once('/')?;
    let (start, end) = range.split_once('-')?;
    let start = start.trim().parse().ok()?;
    let end = end.trim().parse().ok()?;
    let total = if total.trim() == "*" { None } else { Some(total.trim().parse().ok()?) };
    Some((start, end, total))
}

fn mime_from_url(url: &str) -> String {
    let raw = Url::parse(url)
        .ok()
        .and_then(|url| url.query_pairs().find(|(key, _)| key == "mime").map(|(_, value)| value.into_owned()))
        .unwrap_or_default();
    let mime = raw.split(';').next().unwrap_or("").trim();
    if mime.is_empty() { "audio/webm".into() } else { mime.to_owned() }
}

fn clen_from_url(url: &str) -> Option<u64> {
    Url::parse(url).ok()?.query_pairs().find(|(key, _)| key == "clen")?.1.parse().ok()
}

pub(crate) fn ext_from_mime(mime: &str) -> &'static str {
    if mime.contains("webm") {
        "webm"
    } else if mime.contains("mp4") || mime.contains("m4a") {
        "m4a"
    } else {
        "webm"
    }
}

fn invalid_data(message: &str) -> Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    fn stream() -> Stream {
        Stream {
            url: "https://r1.googlevideo.com/videoplayback?clen=12345&mime=audio%2Fwebm%3B+codecs%3D%22opus%22".into(),
            user_agent: Some("agent".into()),
            gain_db: -1.0,
            expires: Instant::now() + std::time::Duration::from_secs(60),
        }
    }

    #[test]
    fn reads_mime_and_size_from_url() {
        let source = TrackSource::new("id", &stream(), None);
        assert_eq!(source.mime, "audio/webm");
        assert_eq!(source.ext, "webm");
        assert_eq!(source.total(), Some(12345));
        assert_eq!(source.user_agent().as_deref(), Some("agent"));
    }

    #[test]
    fn head_cache_keeps_only_sixteen_least_recently_used() {
        let mut cache = HeadCache::new();
        let mut heads = Vec::new();
        for i in 0..HEAD_TRACKS {
            let head = Arc::new(Head::new());
            heads.push(Arc::clone(&head));
            cache.put(format!("track-{i}"), head);
        }
        assert_eq!(cache.len(), HEAD_TRACKS);
        assert!(cache.contains("track-0"));
        let ninth = heads[9].clone();
        cache.put("track-9".into(), ninth);
        let extra = Arc::new(Head::new());
        cache.put("track-new".into(), Arc::clone(&extra));
        assert_eq!(cache.len(), HEAD_TRACKS);
        assert!(!cache.contains("track-0"), "oldest untouched track is evicted");
        assert!(cache.contains("track-9"), "touched track survives");
        assert!(cache.contains("track-new"));
    }

    #[test]
    fn head_buffer_reads_appended_bytes_and_reports_finish() {
        let head = Head::new();
        let (empty, finished) = head.read_from(0, 10);
        assert!(empty.is_empty());
        assert!(!finished);
        head.append(b"abc");
        head.append(b"def");
        assert_eq!(head.read_from(0, 4), (b"abcd".to_vec(), false));
        assert_eq!(head.read_from(4, 10), (b"ef".to_vec(), false));
        head.finish();
        assert_eq!(head.read_from(6, 10), (Vec::new(), true));
    }

    #[test]
    fn parses_content_range() {
        assert_eq!(parse_content_range("bytes 0-1023/5000"), Some((0, 1023, Some(5000))));
        assert_eq!(parse_content_range("bytes 5-9/*"), Some((5, 9, None)));
        assert_eq!(parse_content_range("items 0-1/2"), None);
        assert_eq!(parse_content_range("bytes 0-1"), None);
    }

    #[test]
    fn lru_map_evicts_least_recently_used_and_bounds_entries() {
        let mut map = LruMap::new(3);
        map.insert("a".to_owned(), 1);
        map.insert("b".to_owned(), 2);
        map.insert("c".to_owned(), 3);
        assert_eq!(map.get(&"a".to_owned()), Some(&1));
        map.insert("d".to_owned(), 4);
        assert_eq!(map.len(), 3);
        assert!(!map.contains_key(&"b".to_owned()));
        assert!(map.contains_key(&"a".to_owned()));
        for i in 0..1000 {
            map.insert(format!("k{i}"), i);
        }
        assert_eq!(map.len(), 3);
        assert!(map.contains_key(&"k999".to_owned()));
    }

    #[test]
    fn source_registry_keeps_only_the_latest_sources() {
        let mut state = RegistryState::new();
        let template = stream();
        for i in 0..(SOURCE_TRACKS + 50) {
            let id = format!("track-{i}");
            let source = Arc::new(TrackSource::new(&id, &template, None));
            state.sources.insert(id, source);
        }
        assert_eq!(state.sources.len(), SOURCE_TRACKS);
        assert!(!state.sources.contains_key(&"track-0".to_owned()));
        assert!(state.sources.contains_key(&format!("track-{}", SOURCE_TRACKS + 49)));
    }
}
