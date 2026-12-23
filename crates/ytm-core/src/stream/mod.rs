//! Resolves track IDs to playable URLs: direct player API with in-process JS challenges (see
//! `challenge`), yt-dlp as fallback.

mod challenge;
mod disk_cache;
mod hedge;
mod innertube;
mod proxy;
mod source;
mod ytdlp;

use std::path::PathBuf;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ::rustypipe::client::{ClientType, RustyPipe};
use reqwest::header::{ACCEPT_ENCODING, HeaderMap, HeaderValue};
use tokio::runtime::Handle;

use crate::Result;
use crate::downloads::Pins;
use crate::history::{self, Tracking};
use crate::library::Library;
use crate::settings::{AudioQuality, Settings};
use challenge::Challenges;
use disk_cache::DiskCache;
use proxy::Proxy;
use source::SourceRegistry;
pub(crate) use source::{LruMap, TrackSource, adhoc_source, open_chunk};

const MEMORY_URLS: usize = 128;
const TRACKING_ENTRIES: usize = 128;
const ACTIVE_PLAYS: usize = 64;
/// Drops unfinished play reports older than this.
const ACTIVE_PLAY_MAX_AGE: Duration = Duration::from_secs(60 * 60);
const SIGNED_OUT_TRACKS: usize = 128;
const REFRESH_LOOP_WINDOW: Duration = Duration::from_secs(30);

/// HTTP client for audio byte ranges: no transparent decompression, so ranges stay byte-exact.
pub(crate) fn audio_http_client() -> reqwest::Client {
    audio_http_client_with(Duration::from_secs(5), Duration::from_secs(20))
}

pub(crate) fn audio_http_client_with(connect: Duration, read: Duration) -> reqwest::Client {
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT_ENCODING, HeaderValue::from_static("identity"));
    reqwest::Client::builder()
        .connect_timeout(connect)
        .read_timeout(read)
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .default_headers(headers)
        .build()
        .unwrap_or_else(|_| reqwest::Client::new())
}

#[derive(Debug, Clone)]
pub struct Stream {
    pub url: String,
    /// googlevideo.com can refuse a URL fetched with another client's user agent.
    pub user_agent: Option<String>,
    /// YouTube's loudness normalization, as mpv `volume-gain` in dB.
    pub gain_db: f64,
    expires: Instant,
}

impl Stream {
    /// Local audio file that never expires.
    pub(crate) fn local(path: String, gain_db: f64) -> Self {
        Self {
            url: path,
            user_agent: None,
            gain_db,
            expires: Instant::now() + std::time::Duration::from_secs(365 * 24 * 60 * 60),
        }
    }
}

/// Where a resolved stream came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamSource {
    /// Downloaded audio file on disk.
    DiskAudio,
    /// Resolved URL in memory.
    Memory,
    /// Resolved URL persisted on disk.
    DiskUrl,
    /// YouTube's player API or yt-dlp.
    Network,
}

struct ActivePlay {
    cpn: String,
    started: Instant,
}

/// Resolves and caches stream URLs and the audio disk cache.
pub struct Streams {
    rt: Handle,
    rp: RustyPipe,
    http: reqwest::Client,
    library: Arc<Library>,
    challenges: Challenges,
    /// Present while signed in; yt-dlp reads it for the session.
    session_cookies: PathBuf,
    cache: Mutex<LruMap<String, Stream>>,
    /// Stats URLs from the signed-in player response, by track.
    tracking: Mutex<LruMap<String, Tracking>>,
    /// Play token and start time per track, so playback and watchtime pings match.
    active_plays: Mutex<LruMap<String, ActivePlay>>,
    disk: Arc<DiskCache>,
    /// Pinned downloads, served before the evictable cache and the network.
    pins: Pins,
    sources: Arc<SourceRegistry>,
    proxy: Proxy,
    audio_quality: AtomicU8,
    /// Tracks whose signed-in stream refused ranges past the first MiB.
    signed_out_tracks: Mutex<LruMap<String, ()>>,
    /// Last stale-URL refresh per track, to notice repeat failures.
    recent_refreshes: Mutex<LruMap<String, Instant>>,
}

impl Streams {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        rt: Handle,
        rp: RustyPipe,
        http: reqwest::Client,
        library: Arc<Library>,
        session_cookies: PathBuf,
        challenge_cache: PathBuf,
        stream_cache: PathBuf,
        audio_cache: PathBuf,
        downloads_dir: PathBuf,
    ) -> Self {
        let challenges = Challenges::new(rt.clone(), http.clone(), challenge_cache);
        let audio_http = audio_http_client();
        let disk = Arc::new(DiskCache::new(rt.clone(), audio_http.clone(), stream_cache, audio_cache));
        let server_sources = Arc::new(SourceRegistry::new(rt.clone(), audio_http.clone()));
        let proxy = Proxy::new(audio_http, Arc::clone(&server_sources), Arc::clone(&disk));
        Self {
            rt,
            rp,
            http,
            library,
            challenges,
            session_cookies,
            cache: Mutex::new(LruMap::new(MEMORY_URLS)),
            tracking: Mutex::new(LruMap::new(TRACKING_ENTRIES)),
            active_plays: Mutex::new(LruMap::new(ACTIVE_PLAYS)),
            disk,
            pins: Pins::new(downloads_dir),
            sources: server_sources,
            proxy,
            audio_quality: AtomicU8::new(AudioQuality::Auto as u8),
            signed_out_tracks: Mutex::new(LruMap::new(SIGNED_OUT_TRACKS)),
            recent_refreshes: Mutex::new(LruMap::new(SIGNED_OUT_TRACKS)),
        }
    }

    /// Stream quality for new resolves.
    pub fn set_audio_quality(&self, quality: AudioQuality) {
        self.audio_quality.store(quality as u8, Ordering::Relaxed);
    }

    /// Stream quality for new resolves.
    pub fn audio_quality(&self) -> AudioQuality {
        match self.audio_quality.load(Ordering::Relaxed) {
            1 => AudioQuality::High,
            2 => AudioQuality::Normal,
            3 => AudioQuality::DataSaver,
            _ => AudioQuality::Auto,
        }
    }

    /// Changes the audio cache cap and evicts LRU files above it.
    pub fn set_audio_cache_limit(&self, bytes: u64) {
        self.disk.set_audio_limit(bytes);
    }

    /// Bytes in the downloaded audio cache.
    pub fn audio_cache_bytes(&self) -> u64 {
        self.disk.audio_usage()
    }

    /// Drops resolved URLs and downloaded audio; keeps the session.
    pub fn clear_caches(&self) {
        self.cache.lock().unwrap().clear();
        if let Err(err) = self.disk.clear_urls() {
            eprintln!("ytm: clear persisted stream urls: {err}");
        }
        if let Err(err) = self.disk.clear_audio() {
            eprintln!("ytm: clear audio cache: {err}");
        }
    }

    /// Preloads YouTube's current player so the first track plays without the wait.
    pub fn warm_up(&self) -> Result<()> {
        self.challenges.player().map(drop)
    }

    /// Stream for a track: downloaded file or cached URL.
    pub fn resolve(&self, track_id: &str) -> Result<Stream> {
        Ok(self.resolve_with_source(track_id)?.0)
    }

    /// Like `resolve`, with the cache tier that answered.
    pub fn resolve_with_source(&self, track_id: &str) -> Result<(Stream, StreamSource)> {
        if let Some(stream) = self.pins.cached(track_id) {
            return Ok((stream, StreamSource::DiskAudio));
        }
        if let Some(stream) = self.disk.cached_audio(track_id) {
            return Ok((stream, StreamSource::DiskAudio));
        }
        if let Some(stream) = self.memory_get(track_id) {
            return Ok((self.proxied(track_id, &stream)?, StreamSource::Memory));
        }
        if let Some(stream) = self.disk.load_url(track_id) {
            self.remember(track_id, &stream);
            return Ok((self.proxied(track_id, &stream)?, StreamSource::DiskUrl));
        }
        let stream = self.resolve_network(track_id)?;
        Ok((self.proxied(track_id, &stream)?, StreamSource::Network))
    }

    fn resolve_network(&self, track_id: &str) -> Result<Stream> {
        self.resolve_network_after(track_id, None)
    }

    fn resolve_network_after(&self, track_id: &str, cause: Option<source::RefreshReason>) -> Result<Stream> {
        let signed_in = self.session_cookies.is_file();
        let auth = self.auth_mode(track_id, signed_in, cause);
        let resolved = innertube::resolve(&self.rt, &self.rp, &self.challenges, track_id, auth, self.audio_quality());
        let stream = match resolved {
            Ok(resolved) => {
                if let Some(tracking) = resolved.tracking {
                    self.tracking.lock().unwrap().insert(track_id.to_owned(), tracking);
                }
                resolved.stream
            }
            Err(err) => {
                eprintln!("ytm: direct resolve failed for {track_id} ({err}); trying yt-dlp");
                ytdlp::resolve(
                    track_id,
                    signed_in.then_some(self.session_cookies.as_path()),
                    &self.challenges.ytdlp_js_runtimes(),
                )?
            }
        };
        self.remember(track_id, &stream);
        if let Err(err) = self.disk.save_url(track_id, &stream) {
            eprintln!("ytm: persist stream url for {track_id}: {err}");
        }
        Ok(stream)
    }

    fn auth_mode(&self, track_id: &str, signed_in: bool, cause: Option<source::RefreshReason>) -> innertube::AuthMode {
        if !signed_in {
            return innertube::AuthMode::SignedOut { fresh_visitor: cause.is_some() };
        }
        let key = track_id.to_owned();
        let known_signed_out = self.signed_out_tracks.lock().unwrap().get(&key).is_some();
        let fallback = match cause {
            Some(source::RefreshReason::ProbeFailed) => true,
            Some(source::RefreshReason::Stale) => {
                let now = Instant::now();
                let mut recent = self.recent_refreshes.lock().unwrap();
                recent.retain(|_, at| now.saturating_duration_since(*at) < REFRESH_LOOP_WINDOW);
                let repeat = recent.get(&key).is_some();
                let _ = recent.insert(key.clone(), now);
                repeat
            }
            None => false,
        };
        if known_signed_out || fallback {
            let _ = self.signed_out_tracks.lock().unwrap().insert(key, ());
            innertube::AuthMode::SignedOut { fresh_visitor: cause.is_some() || known_signed_out }
        } else {
            innertube::AuthMode::SignedIn
        }
    }

    /// Drops a stale cached URL (memory and disk) and resolves a fresh one from the network.
    fn refresh_stream(&self, track_id: &str, reason: source::RefreshReason) -> Result<Stream> {
        self.cache.lock().unwrap().remove(&track_id.to_owned());
        if let Err(err) = self.disk.remove_url(track_id) {
            eprintln!("ytm: remove stale stream url for {track_id}: {err}");
        }
        self.resolve_network_after(track_id, Some(reason))
    }

    /// Lets the proxy re-resolve stale stream URLs while keeping the client connection open.
    pub(crate) fn install_refresher(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        self.sources.set_refresher(Arc::new(move |track_id, reason| {
            let streams = weak.upgrade().ok_or_else(|| "stream service dropped".to_owned())?;
            streams.refresh_stream(track_id, reason).map_err(|err| err.to_string())
        }));
    }

    /// Loopback URL for mpv, and starts the head preload.
    fn proxied(&self, track_id: &str, upstream: &Stream) -> Result<Stream> {
        let url = self.proxy.url_for(track_id)?;
        self.sources.ensure(track_id, upstream);
        Ok(Stream { url, user_agent: None, gain_db: upstream.gain_db, expires: upstream.expires })
    }

    /// Makes a playing track reach the audio cache, waiting briefly for the proxy read-through.
    pub fn keep(&self, track_id: &str) {
        if self.disk.is_cached(track_id) || self.disk.is_download_active(track_id) {
            return;
        }
        let Some(stream) = self.memory_get(track_id).or_else(|| self.disk.load_url(track_id)) else {
            return;
        };
        let disk = Arc::clone(&self.disk);
        let id = track_id.to_owned();
        self.rt.spawn(async move {
            for _ in 0..10 {
                if disk.is_cached(&id) || disk.is_download_active(&id) {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            if !disk.is_cached(&id) && !disk.is_download_active(&id) {
                disk.start_download(&id, &stream);
            }
        });
    }

    /// Drops in-memory URLs; the disk cache stays.
    pub fn clear_memory_cache(&self) {
        self.cache.lock().unwrap().clear();
    }

    /// Reports a play start when signed in and history reporting is on.
    pub fn report_started(&self, track_id: &str) {
        if !self.should_report() {
            return;
        }
        let Some(tracking) = self.tracking_for(track_id) else { return };
        let cpn = history::new_cpn();
        let now = Instant::now();
        let play = ActivePlay { cpn: cpn.clone(), started: now };
        {
            let mut plays = self.active_plays.lock().unwrap();
            plays.retain(|_, play| now.saturating_duration_since(play.started) < ACTIVE_PLAY_MAX_AGE);
            plays.insert(track_id.to_owned(), play);
        }
        let url = tracking.playback_ping_url(&cpn);
        if self.send_report(track_id, "playback", &url) {
            self.record_reported(track_id);
        }
    }

    /// Reports watch time when the track ends or is skipped.
    pub fn report_stopped(&self, track_id: &str, seconds_played: f64) {
        let play = self.active_plays.lock().unwrap().remove(&track_id.to_owned());
        if !self.should_report() {
            return;
        }
        let Some(tracking) = self.tracking_for(track_id) else { return };
        if !tracking.should_send_watchtime(seconds_played) {
            return;
        }
        let cpn = play.as_ref().map_or_else(history::new_cpn, |play| play.cpn.clone());
        let real_time = play.map_or(seconds_played, |play| play.started.elapsed().as_secs_f64());
        let url = tracking.watchtime_ping_url(&cpn, seconds_played, real_time);
        if self.send_report(track_id, "watchtime", &url) {
            self.record_reported(track_id);
        }
    }

    fn should_report(&self) -> bool {
        if !Settings::load().report_history {
            return false;
        }
        self.session_cookies.is_file() && self.rp.query().auth_enabled(ClientType::DesktopMusic)
    }

    fn tracking_for(&self, track_id: &str) -> Option<Tracking> {
        {
            let mut tracking = self.tracking.lock().unwrap();
            if let Some(tracking) = tracking.get(&track_id.to_owned()).cloned() {
                return Some(tracking);
            }
        }
        let fetched = innertube::fetch_tracking(&self.rt, &self.rp, &self.challenges, track_id)
            .map_err(|err| eprintln!("ytm: fetch tracking for {track_id}: {err}"))
            .ok()
            .flatten()?;
        self.tracking.lock().unwrap().insert(track_id.to_owned(), fetched.clone());
        Some(fetched)
    }

    fn send_report(&self, track_id: &str, kind: &str, url: &url::Url) -> bool {
        let Some(cookie) = history::cookie_header(&self.session_cookies) else {
            eprintln!("ytm: no session cookies to report {kind} for {track_id}");
            return false;
        };
        let user_agent = self.rp.query().user_agent(ClientType::DesktopMusic).into_owned();
        let http = self.http.clone();
        match self.rt.block_on(async move { history::send_ping(&http, url, &cookie, &user_agent).await }) {
            Ok(status) if status.is_success() => true,
            Ok(status) => {
                eprintln!("ytm: {kind} report for {track_id}: {status}");
                false
            }
            Err(err) => {
                eprintln!("ytm: {kind} report for {track_id} failed: {err}");
                false
            }
        }
    }

    fn record_reported(&self, track_id: &str) {
        if let Err(err) = self.library.record_reported(track_id) {
            eprintln!("ytm: record own play for {track_id}: {err}");
        }
    }

    /// Drops cached URLs and buffers tied to the previous session.
    pub(crate) fn invalidate(&self) {
        self.cache.lock().unwrap().clear();
        self.tracking.lock().unwrap().clear();
        self.active_plays.lock().unwrap().clear();
        self.signed_out_tracks.lock().unwrap().clear();
        self.recent_refreshes.lock().unwrap().clear();
        self.sources.clear();
        if let Err(err) = self.disk.clear_urls() {
            eprintln!("ytm: clear persisted stream urls: {err}");
        }
    }

    #[cfg(test)]
    pub(crate) fn disk_cache(&self) -> &Arc<DiskCache> {
        &self.disk
    }

    fn remember(&self, track_id: &str, stream: &Stream) {
        let now = Instant::now();
        if stream.expires <= now {
            return;
        }
        let mut cache = self.cache.lock().unwrap();
        cache.retain(|_, cached| cached.expires > now);
        cache.insert(track_id.to_owned(), stream.clone());
    }

    fn memory_get(&self, track_id: &str) -> Option<Stream> {
        let mut cache = self.cache.lock().unwrap();
        let key = track_id.to_owned();
        let live = cache.get(&key).filter(|stream| stream.expires > Instant::now()).cloned();
        if live.is_none() {
            cache.remove(&key);
        }
        live
    }
}
