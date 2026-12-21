use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use rune::{Live, LiveText};
use ytm_core::{PlayerEvent, Track, format_duration};

use super::{State, spawn};

pub(super) const SEEK_STEP_SECONDS: f64 = 10.0;

/// The queue and what mpv is doing with it.
pub(crate) struct Playback {
    pub(crate) queue: Vec<Track>,
    pub(crate) current: Option<usize>,
    pub(crate) paused: bool,
    /// Between a click and mpv reporting the stream's duration.
    pub(crate) buffering: bool,
    /// Seconds; 0 until known.
    pub(crate) duration: f64,
    /// 0 to 1. Written from mpv's thread, drawn without running `view`.
    pub(crate) progress: Live<f32>,
    pub(crate) elapsed: LiveText,
    /// Slider position, 0 to 100 percent.
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    /// Leftover fractional notches from precise trackpad scrolling.
    pub(crate) wheel_remainder: f32,
    /// Seconds, as `f64` bits. Written from mpv's thread; read for system media controls.
    position: Arc<AtomicU64>,
    /// Incremented by each play request, so a slow one that a newer one replaced can tell.
    request: Arc<AtomicU64>,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            queue: Vec::new(),
            current: None,
            paused: true,
            buffering: false,
            duration: 0.0,
            progress: Live::new(0.0),
            elapsed: LiveText::new(""),
            volume: ytm_core::Settings::default().volume,
            muted: false,
            wheel_remainder: 0.0,
            position: Arc::default(),
            request: Arc::default(),
        }
    }
}

impl Playback {
    pub(crate) fn now_playing(&self) -> Option<&Track> {
        self.queue.get(self.current?)
    }

    pub(super) fn position(&self) -> f64 {
        f64::from_bits(self.position.load(Ordering::Relaxed))
    }

    fn set_position(&self, seconds: f64) {
        self.position.store(seconds.to_bits(), Ordering::Relaxed);
    }

    pub(crate) fn is_muted(&self) -> bool {
        self.muted || self.volume <= 0.0
    }
}

impl State {
    /// mpv reports the position about 15 times a second. Writing it into `Live` values redraws
    /// only the progress bar and the time.
    pub(super) fn player_events(&self) -> impl FnMut(PlayerEvent) + Send + 'static {
        let (progress, elapsed) = (self.playback.progress.clone(), self.playback.elapsed.clone());
        let position = Arc::clone(&self.playback.position);
        let handle = self.handle.clone();
        let (mut duration, mut shown_second) = (0.0, u32::MAX);
        move |event| match event {
            PlayerEvent::Position(t) => {
                position.store(t.to_bits(), Ordering::Relaxed);
                if duration > 0.0 {
                    progress.set((t / duration).clamp(0.0, 1.0) as f32);
                }
                let second = t as u32;
                if second != shown_second {
                    shown_second = second;
                    elapsed.set(format_duration(second).as_str());
                }
            }
            PlayerEvent::Duration(d) => {
                duration = d;
                handle.update(move |s, _| {
                    s.playback.duration = d;
                    s.playback.buffering = false;
                    s.publish_now_playing();
                    s.publish_playback();
                });
            }
            PlayerEvent::Paused(paused) => handle.update(move |s, _| {
                s.playback.paused = paused;
                s.publish_playback();
            }),
            PlayerEvent::Ended => handle.update(|s, _| s.next()),
            PlayerEvent::Failed => handle.update(|s, _| {
                s.playback.buffering = false;
                s.error = Some("mpv could not play this track".into());
            }),
        }
    }

    /// Plays a track from the main list the way YouTube Music does: the track, then its radio.
    pub(crate) fn play_from_browse(&mut self, index: usize) {
        let Some(track) = self.browse.tracks.get(index).cloned() else { return };
        self.play_tracks(vec![track], 0, true);
    }

    pub(crate) fn play_track(&mut self, track: Track) {
        self.play_tracks(vec![track], 0, true);
    }

    /// Plays `tracks` starting at `index`. With `with_radio`, the queue holds that track and its
    /// radio appends after it; otherwise the queue is exactly `tracks`.
    pub(crate) fn play_tracks(&mut self, tracks: Vec<Track>, index: usize, with_radio: bool) {
        let Some(track) = tracks.get(index).cloned() else { return };
        if !with_radio {
            self.playback.queue = tracks;
            self.play_at(index);
            return;
        }
        self.playback.queue = vec![track.clone()];
        self.play_at(0);
        let (Some(client), handle) = (self.client(), self.handle.clone()) else { return };
        spawn("ytm-radio", move || {
            let Ok(radio) = client.catalog().radio(&track.id) else { return };
            handle.update(move |s, _| {
                if s.playback.queue.first().is_some_and(|t| t.id == track.id) {
                    s.playback.queue.extend(radio.into_iter().filter(|t| t.id != track.id));
                    s.prefetch_next();
                }
            });
        });
    }

    pub(crate) fn play_at(&mut self, index: usize) {
        let (Some(client), Some(player)) = (self.client(), self.player().cloned()) else { return };
        let Some(track) = self.playback.queue.get(index).cloned() else { return };
        self.fetch_artwork(track.cover.iter().cloned().collect());
        let playback = &mut self.playback;
        playback.current = Some(index);
        playback.buffering = true;
        playback.duration = 0.0;
        playback.progress.snap(0.0);
        playback.elapsed.set("0:00");
        playback.set_position(0.0);
        let request = playback.request.fetch_add(1, Ordering::SeqCst) + 1;
        let latest = Arc::clone(&playback.request);
        self.error = None;
        self.publish_now_playing();

        let handle = self.handle.clone();
        spawn("ytm-play", move || {
            let played = client.streams().resolve(&track.id).and_then(|stream| {
                if latest.load(Ordering::SeqCst) != request {
                    return Ok(());
                }
                player.load(&stream)?;
                client.streams().keep(&track.id);
                client.library().record_play(&track)
            });
            handle.update(move |s, _| match played {
                Ok(()) => s.prefetch_next(),
                Err(err) => {
                    s.playback.buffering = false;
                    s.error = Some(format!("Could not play {}: {err}", track.title));
                }
            });
        });
    }

    /// Plays the next track in the queue, or stops after the last one.
    pub(crate) fn next(&mut self) {
        match self.playback.current {
            Some(i) if i + 1 < self.playback.queue.len() => self.play_at(i + 1),
            _ => self.stop(),
        }
    }

    /// Stops playback and keeps the queue.
    pub(crate) fn stop(&mut self) {
        if let Some(player) = self.player() {
            player.stop().ok();
        }
        let playback = &mut self.playback;
        playback.current = None;
        playback.buffering = false;
        playback.duration = 0.0;
        playback.progress.snap(0.0);
        playback.elapsed.set("");
        playback.set_position(0.0);
        self.publish_playback();
    }

    pub(crate) fn previous(&mut self) {
        if let Some(i) = self.playback.current {
            self.play_at(i.saturating_sub(1));
        }
    }

    pub(crate) fn toggle_pause(&mut self) {
        if let Some(player) = self.player() {
            player.toggle_pause().ok();
        }
    }

    pub(super) fn seek_forward(&self) {
        self.seek_by(SEEK_STEP_SECONDS);
    }

    pub(super) fn seek_back(&self) {
        self.seek_by(-SEEK_STEP_SECONDS);
    }

    pub(super) fn seek_by(&self, seconds: f64) {
        self.seek_to(self.playback.position() + seconds);
    }

    pub(super) fn seek_to(&self, seconds: f64) {
        let Some(player) = self.player() else { return };
        if self.playback.now_playing().is_none() {
            return;
        }
        let duration = if self.playback.duration > 0.0 { self.playback.duration } else { f64::MAX };
        let target = seconds.clamp(0.0, duration);
        if player.seek(target).is_ok() {
            // mpv reports the new position on its next tick; tell media widgets now.
            self.playback.set_position(target);
            self.publish_playback();
        }
    }
}
