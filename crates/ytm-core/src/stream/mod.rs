//! Turning a track ID into an audio URL that mpv can play.
//!
//! ytm asks YouTube's player API itself and answers its JavaScript challenges in-process (see
//! [`challenge`]), which takes a few hundred milliseconds. yt-dlp is the fallback: slower, a
//! process per track, but its fixes land within hours when YouTube changes something.

mod challenge;
mod disk_cache;
mod hedge;
mod innertube;
mod proxy;
mod source;
mod ytdlp;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use ::rustypipe::client::{ClientType, RustyPipe};
use tokio::runtime::Handle;

use crate::Result;
use crate::history::{self, Tracking};
use crate::library::Library;
use crate::settings::Settings;
use challenge::Challenges;
use disk_cache::DiskCache;
use proxy::Proxy;
use source::SourceRegistry;

#[derive(Debug, Clone)]
pub struct Stream {
    pub url: String,
    /// googlevideo.com can refuse a URL fetched with another client's user agent.
    pub user_agent: Option<String>,
    /// YouTube's loudness normalization, as mpv `volume-gain` in dB.
    pub gain_db: f64,
    expires: Instant,
}

/// Where a resolved stream came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamSource {
    /// A downloaded audio file on disk, played from its local path.
    DiskAudio,
    /// A resolved URL remembered in memory.
    Memory,
    /// A resolved URL persisted on disk before a restart.
    DiskUrl,
    /// YouTube's player API or yt-dlp.
    Network,
}

struct ActivePlay {
    cpn: String,
    started: Instant,
}

/// Resolves and caches stream URLs, and downloads played tracks to a disk audio cache.
pub struct Streams {
    rt: Handle,
    rp: RustyPipe,
    http: reqwest::Client,
    library: Arc<Library>,
    challenges: Challenges,
    /// Present while signed in; yt-dlp reads it for the session.
    session_cookies: PathBuf,
    cache: Mutex<HashMap<String, Stream>>,
    /// Stats URLs from the signed-in player response, by track.
    tracking: Mutex<HashMap<String, Tracking>>,
    /// The play token and start time of each track's current play, so its playback and watchtime
    /// pings match.
    active_plays: Mutex<HashMap<String, ActivePlay>>,
    disk: Arc<DiskCache>,
    sources: Arc<SourceRegistry>,
    proxy: Proxy,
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
    ) -> Self {
        let challenges = Challenges::new(rt.clone(), http.clone(), challenge_cache);
        let disk = Arc::new(DiskCache::new(rt.clone(), http.clone(), stream_cache, audio_cache));
        let sources = Arc::new(SourceRegistry::new(rt.clone(), http.clone()));
        let proxy = Proxy::new(http.clone(), Arc::clone(&sources), Arc::clone(&disk));
        Self {
            rt,
            rp,
            http,
            library,
            challenges,
            session_cookies,
            cache: Mutex::default(),
            tracking: Mutex::default(),
            active_plays: Mutex::default(),
            disk,
            sources,
            proxy,
        }
    }

    /// Gets YouTube's current player ready, so the first track plays without that wait. Slow
    /// only after YouTube ships a new player; call it at startup, off the UI thread.
    pub fn warm_up(&self) -> Result<()> {
        self.challenges.player().map(drop)
    }

    /// The audio stream for a track: a downloaded file if there is one, otherwise a URL, cached
    /// in memory and on disk until shortly before YouTube expires it.
    pub fn resolve(&self, track_id: &str) -> Result<Stream> {
        Ok(self.resolve_with_source(track_id)?.0)
    }

    /// Like `resolve`, and reports which cache answered.
    pub fn resolve_with_source(&self, track_id: &str) -> Result<(Stream, StreamSource)> {
        if let Some(stream) = self.disk.cached_audio(track_id) {
            return Ok((stream, StreamSource::DiskAudio));
        }
        if let Some(stream) = self.memory_get(track_id) {
            return Ok((self.proxied(track_id, &stream)?, StreamSource::Memory));
        }
        if let Some(stream) = self.disk.load_url(track_id) {
            self.cache.lock().unwrap().insert(track_id.to_owned(), stream.clone());
            return Ok((self.proxied(track_id, &stream)?, StreamSource::DiskUrl));
        }
        let signed_in = self.session_cookies.is_file();
        let resolved = innertube::resolve(&self.rt, &self.rp, &self.challenges, track_id, signed_in);
        let stream = match resolved {
            Ok(resolved) => {
                if let Some(tracking) = resolved.tracking {
                    self.tracking.lock().unwrap().insert(track_id.to_owned(), tracking);
                }
                resolved.stream
            }
            Err(err) => {
                eprintln!("ytm: could not resolve {track_id} directly ({err}); trying yt-dlp");
                ytdlp::resolve(
                    track_id,
                    signed_in.then_some(self.session_cookies.as_path()),
                    &self.challenges.ytdlp_js_runtimes(),
                )?
            }
        };
        self.cache.lock().unwrap().insert(track_id.to_owned(), stream.clone());
        if let Err(err) = self.disk.save_url(track_id, &stream) {
            eprintln!("ytm: could not persist stream URL for {track_id}: {err}");
        }
        Ok((self.proxied(track_id, &stream)?, StreamSource::Network))
    }

    /// Returns the loopback URL mpv plays, and starts the track's head preload.
    fn proxied(&self, track_id: &str, upstream: &Stream) -> Result<Stream> {
        let url = self.proxy.url_for(track_id)?;
        self.sources.ensure(track_id, upstream);
        Ok(Stream { url, user_agent: None, gain_db: upstream.gain_db, expires: upstream.expires })
    }

    /// Makes sure a playing track reaches the audio cache. A proxy read-through usually claims the
    /// write first; wait briefly for mpv's request before starting a standalone download.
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

    /// Drops in-memory URLs; the persisted URL cache stays. Used by the probe to show the disk tier.
    pub fn clear_memory_cache(&self) {
        self.cache.lock().unwrap().clear();
    }

    /// Report that a track started playing, so the account's YouTube Music history records it.
    /// Does nothing when signed out or when `report_history` is off.
    pub fn report_started(&self, track_id: &str) {
        if !self.should_report() {
            return;
        }
        let Some(tracking) = self.tracking_for(track_id) else { return };
        let cpn = history::new_cpn();
        let play = ActivePlay { cpn: cpn.clone(), started: Instant::now() };
        self.active_plays.lock().unwrap().insert(track_id.to_owned(), play);
        let url = tracking.playback_ping_url(&cpn);
        if self.send_report(track_id, "playback", &url) {
            self.record_reported(track_id);
        }
    }

    /// Report how much of a track was watched, when it ended or was skipped after a while.
    pub fn report_stopped(&self, track_id: &str, seconds_played: f64) {
        if !self.should_report() {
            return;
        }
        let Some(tracking) = self.tracking_for(track_id) else { return };
        if !tracking.should_send_watchtime(seconds_played) {
            return;
        }
        let play = self.active_plays.lock().unwrap().remove(track_id);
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
        if let Some(tracking) = self.tracking.lock().unwrap().get(track_id).cloned() {
            return Some(tracking);
        }
        let fetched = innertube::fetch_tracking(&self.rt, &self.rp, &self.challenges, track_id)
            .map_err(|err| eprintln!("ytm: could not fetch tracking for {track_id}: {err}"))
            .ok()
            .flatten()?;
        self.tracking.lock().unwrap().insert(track_id.to_owned(), fetched.clone());
        Some(fetched)
    }

    fn send_report(&self, track_id: &str, kind: &str, url: &url::Url) -> bool {
        let Some(cookie) = history::cookie_header(&self.session_cookies) else {
            eprintln!("ytm: cannot report {kind} for {track_id}: no session cookies");
            return false;
        };
        let user_agent = self.rp.query().user_agent(ClientType::DesktopMusic).into_owned();
        let http = self.http.clone();
        match self.rt.block_on(async move { history::send_ping(&http, url, &cookie, &user_agent).await }) {
            Ok(status) if status.is_success() => true,
            Ok(status) => {
                eprintln!("ytm: {kind} report for {track_id} returned {status}");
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
            eprintln!("ytm: could not record own play for {track_id}: {err}");
        }
    }

    /// Drops cached URLs and buffers, which belong to the session that resolved them.
    pub(crate) fn invalidate(&self) {
        self.cache.lock().unwrap().clear();
        self.tracking.lock().unwrap().clear();
        self.active_plays.lock().unwrap().clear();
        self.sources.clear();
        if let Err(err) = self.disk.clear_urls() {
            eprintln!("ytm: could not clear persisted stream URLs: {err}");
        }
    }

    fn memory_get(&self, track_id: &str) -> Option<Stream> {
        let mut cache = self.cache.lock().unwrap();
        let live = cache.get(track_id).filter(|stream| stream.expires > Instant::now()).cloned();
        if live.is_none() {
            cache.remove(track_id);
        }
        live
    }
}
