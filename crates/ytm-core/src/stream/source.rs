//! Per-track upstream sources, their in-memory head buffers, and the hedged range fetches.

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

use reqwest::header::{CONTENT_LENGTH, CONTENT_RANGE};
use tokio::runtime::Handle;
use tokio::sync::watch;
use url::Url;

use super::Stream;
use super::hedge;
use crate::{Error, Result};

/// How much of the start of a track is kept in memory.
pub(crate) const HEAD_CAP: u64 = 512 * 1024;
/// How many track heads stay in memory at once.
pub(crate) const HEAD_TRACKS: usize = 16;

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

    /// Copies up to `max` bytes starting at `offset`; also reports whether the preload ended.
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
    origin_url: String,
    url: Mutex<String>,
    pub(crate) user_agent: Option<String>,
    pub(crate) mime: String,
    pub(crate) ext: &'static str,
    pub(crate) gain_db: f64,
    total: AtomicU64,
    head: Mutex<Weak<Head>>,
}

impl TrackSource {
    fn new(track_id: &str, stream: &Stream) -> Self {
        let mime = mime_from_url(&stream.url);
        let ext = ext_from_mime(&mime);
        let total = clen_from_url(&stream.url).unwrap_or(0);
        Self {
            id: track_id.to_owned(),
            origin_url: stream.url.clone(),
            url: Mutex::new(stream.url.clone()),
            user_agent: stream.user_agent.clone(),
            mime,
            ext,
            gain_db: stream.gain_db,
            total: AtomicU64::new(total),
            head: Mutex::new(Weak::new()),
        }
    }

    fn matches(&self, stream: &Stream) -> bool {
        self.origin_url == stream.url
    }

    pub(crate) fn url(&self) -> String {
        self.url.lock().unwrap().clone()
    }

    fn set_url(&self, url: &str) {
        let mut current = self.url.lock().unwrap();
        if current.as_str() != url {
            *current = url.to_owned();
        }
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

pub(crate) struct OpenedChunk {
    pub(crate) response: reqwest::Response,
    /// Inclusive range the response actually contains.
    pub(crate) start: u64,
    pub(crate) end: u64,
}

pub(crate) async fn open_chunk(
    http: &reqwest::Client,
    source: &Arc<TrackSource>,
    start: u64,
    end: u64,
) -> Result<OpenedChunk> {
    let end = match source.total() {
        Some(total) => end.min(total.saturating_sub(1)),
        None => end,
    };
    if start > end {
        return Err(invalid_data("empty upstream range"));
    }
    let url = source.url();
    let (response, final_url) = hedge::open_range(http, &url, source.user_agent.as_deref(), start, end).await?;
    source.set_url(&final_url);

    let status = response.status();
    let content_range =
        response.headers().get(CONTENT_RANGE).and_then(|value| value.to_str().ok()).and_then(parse_content_range);
    let content_length = response
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse::<u64>().ok());

    let (actual_start, actual_end) = if let Some((range_start, range_end, total)) = content_range {
        if let Some(total) = total {
            source.set_total(total);
        }
        (range_start, range_end)
    } else if status == 200 {
        if start != 0 {
            return Err(invalid_data("upstream ignored the byte range"));
        }
        let total = source.total().or(content_length);
        if let Some(total) = total {
            source.set_total(total);
        }
        let end = total.map_or(end, |total| total.saturating_sub(1).min(end));
        (0, end)
    } else if status == 206 {
        let length = content_length.ok_or_else(|| invalid_data("partial response without a length"))?;
        (start, start + length.saturating_sub(1))
    } else {
        return Err(invalid_data("unexpected upstream status"));
    };

    Ok(OpenedChunk { response, start: actual_start, end: actual_end })
}

pub(crate) struct SourceRegistry {
    rt: Handle,
    http: reqwest::Client,
    inner: Mutex<RegistryState>,
}

#[derive(Default)]
struct RegistryState {
    sources: HashMap<String, Arc<TrackSource>>,
    heads: HeadCache,
}

impl SourceRegistry {
    pub(crate) fn new(rt: Handle, http: reqwest::Client) -> Self {
        Self { rt, http, inner: Mutex::default() }
    }

    /// Gets or creates the source for a resolved stream and starts its head preload.
    pub(crate) fn ensure(&self, track_id: &str, stream: &Stream) -> Arc<TrackSource> {
        let (source, start_preload) = {
            let mut inner = self.inner.lock().unwrap();
            if let Some(source) = inner.sources.get(track_id).cloned()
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
                let source = Arc::new(TrackSource::new(track_id, stream));
                let head = Arc::new(Head::new());
                source.set_head(&head);
                inner.sources.insert(track_id.to_owned(), Arc::clone(&source));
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
        self.inner.lock().unwrap().sources.get(track_id).cloned()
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
    let opened = open_chunk(http, source, 0, end).await?;
    if opened.start != 0 {
        return Err(invalid_data("head response did not start at byte 0"));
    }
    let mut response = opened.response;
    let mut remaining = opened.end - opened.start + 1;
    while remaining > 0 {
        let Some(bytes) = response.chunk().await? else { break };
        let take = bytes.len().min(remaining as usize);
        head.append(&bytes[..take]);
        remaining -= take as u64;
        if take < bytes.len() {
            break;
        }
    }
    Ok(())
}

/// Waits for the total size from the URL, the head preload's Content-Range, or a small probe.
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
    let opened = open_chunk(http, source, 0, 0).await?;
    drop(opened);
    source.total().ok_or_else(|| invalid_data("upstream did not report the total size"))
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
        let source = TrackSource::new("id", &stream());
        assert_eq!(source.mime, "audio/webm");
        assert_eq!(source.ext, "webm");
        assert_eq!(source.total(), Some(12345));
        assert_eq!(source.user_agent.as_deref(), Some("agent"));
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
}
