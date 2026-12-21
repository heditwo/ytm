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

use ::rustypipe::client::RustyPipe;
use tokio::runtime::Handle;

use crate::Result;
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

/// Resolves and caches stream URLs, and downloads played tracks to a disk audio cache.
pub struct Streams {
    rt: Handle,
    rp: RustyPipe,
    challenges: Challenges,
    /// Present while signed in; yt-dlp reads it for the session.
    session_cookies: PathBuf,
    cache: Mutex<HashMap<String, Stream>>,
    disk: Arc<DiskCache>,
    sources: Arc<SourceRegistry>,
    proxy: Proxy,
}

impl Streams {
    pub(crate) fn new(
        rt: Handle,
        rp: RustyPipe,
        http: reqwest::Client,
        session_cookies: PathBuf,
        challenge_cache: PathBuf,
        stream_cache: PathBuf,
        audio_cache: PathBuf,
    ) -> Self {
        let challenges = Challenges::new(rt.clone(), http.clone(), challenge_cache);
        let disk = Arc::new(DiskCache::new(rt.clone(), http.clone(), stream_cache, audio_cache));
        let sources = Arc::new(SourceRegistry::new(rt.clone(), http.clone()));
        let proxy = Proxy::new(http, Arc::clone(&sources), Arc::clone(&disk));
        Self { rt, rp, challenges, session_cookies, cache: Mutex::default(), disk, sources, proxy }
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
        let stream = innertube::resolve(&self.rt, &self.rp, &self.challenges, track_id, signed_in).or_else(|err| {
            eprintln!("ytm: could not resolve {track_id} directly ({err}); trying yt-dlp");
            ytdlp::resolve(
                track_id,
                signed_in.then_some(self.session_cookies.as_path()),
                &self.challenges.ytdlp_js_runtimes(),
            )
        })?;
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

    /// Drops cached URLs and buffers, which belong to the session that resolved them.
    pub(crate) fn invalidate(&self) {
        self.cache.lock().unwrap().clear();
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
