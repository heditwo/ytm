//! Turning a track ID into an audio URL that mpv can play.
//!
//! There are two resolvers. rustypipe is in-process and fast when it works, but YouTube breaks
//! it from time to time until a rustypipe release catches up. yt-dlp is a subprocess and slower,
//! but its fixes land within hours, and with the user's session it picks Premium formats.

mod rustypipe;
mod ytdlp;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use ::rustypipe::client::RustyPipe;
use tokio::runtime::Handle;

use crate::Result;

/// After rustypipe fails, use only yt-dlp for this long.
const RUSTYPIPE_BACKOFF: Duration = Duration::from_secs(30 * 60);

#[derive(Debug, Clone)]
pub struct Stream {
    pub url: String,
    /// googlevideo.com answers 403 unless the user agent matches the client that got the URL.
    pub user_agent: Option<String>,
    /// YouTube's loudness normalization, as mpv `volume-gain` in dB.
    pub gain_db: f64,
    expires: Instant,
}

/// Resolves and caches stream URLs.
pub struct Streams {
    rt: Handle,
    rp: RustyPipe,
    http: reqwest::Client,
    session_cookies: PathBuf,
    cache: Mutex<HashMap<String, Stream>>,
    rustypipe_down_until: Mutex<Option<Instant>>,
}

impl Streams {
    pub(crate) fn new(rt: Handle, rp: RustyPipe, http: reqwest::Client, session_cookies: PathBuf) -> Self {
        Self { rt, rp, http, session_cookies, cache: Mutex::default(), rustypipe_down_until: Mutex::default() }
    }

    /// The audio stream for a track. Cached until shortly before YouTube expires the URL, so
    /// resolving the next track ahead of time makes skipping instant.
    pub fn resolve(&self, track_id: &str) -> Result<Stream> {
        if let Some(stream) = self.cache.lock().unwrap().get(track_id)
            && stream.expires > Instant::now()
        {
            return Ok(stream.clone());
        }
        let stream = if self.use_rustypipe() {
            rustypipe::resolve(&self.rt, &self.rp, &self.http, track_id).or_else(|err| {
                eprintln!("ytm: rustypipe could not resolve {track_id} ({err}); using yt-dlp for a while");
                *self.rustypipe_down_until.lock().unwrap() = Some(Instant::now() + RUSTYPIPE_BACKOFF);
                self.resolve_ytdlp(track_id)
            })
        } else {
            self.resolve_ytdlp(track_id)
        }?;
        self.cache.lock().unwrap().insert(track_id.to_owned(), stream.clone());
        Ok(stream)
    }

    /// Drops cached URLs, which belong to the session that resolved them.
    pub(crate) fn invalidate(&self) {
        self.cache.lock().unwrap().clear();
    }

    /// Signed in, yt-dlp is the resolver that picks Premium formats, so skip rustypipe.
    fn use_rustypipe(&self) -> bool {
        !self.session_cookies.is_file()
            && self.rustypipe_down_until.lock().unwrap().is_none_or(|until| Instant::now() > until)
    }

    fn resolve_ytdlp(&self, track_id: &str) -> Result<Stream> {
        let cookies = self.session_cookies.is_file().then_some(self.session_cookies.as_path());
        ytdlp::resolve(track_id, cookies)
    }
}
