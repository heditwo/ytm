use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{Drag, Key, KeyEvent, Live, LiveText, Phase, Tx};
use ytm_core::{PlayerEvent, RepeatMode, Settings, StreamSource, Track, clamp_crossfade, format_duration, same_album};

use super::{State, spawn};

pub(super) const SEEK_STEP_SECONDS: f64 = 10.0;
const SLIDER_KEY_STEP_SECONDS: f64 = 5.0;
const MAX_STREAM_RETRIES: u32 = 2;

/// Seek bar hover state; the knob updates from mpv's thread.
pub(crate) struct SeekHover {
    pub(crate) active: bool,
    pub(crate) pointer: Live<[f32; 2]>,
    pub(crate) pointer_fraction: Live<f32>,
    pub(crate) time: LiveText,
    pub(crate) knob: Live<[f32; 2]>,
    width: Arc<AtomicU32>,
}

impl Default for SeekHover {
    fn default() -> Self {
        Self {
            active: false,
            pointer: Live::new([0.0, 0.0]),
            pointer_fraction: Live::new(0.0),
            time: LiveText::new(""),
            knob: Live::new([0.0, 0.0]),
            width: Arc::default(),
        }
    }
}

impl SeekHover {
    fn knob_mover(&self) -> impl Fn(f32) + Send + 'static {
        let (knob, width) = (self.knob.clone(), Arc::clone(&self.width));
        move |fraction| {
            knob.set([fraction * f32::from_bits(width.load(Ordering::Relaxed)), 0.0]);
        }
    }

    fn set_width(&self, width: f32) {
        self.width.store(width.max(0.0).to_bits(), Ordering::Relaxed);
    }
}

pub(crate) struct Playback {
    pub(crate) queue: Vec<Track>,
    pub(crate) current: Option<usize>,
    pub(crate) paused: bool,
    /// Phone track shown until Play loads it.
    pub(crate) pending: bool,
    /// Waiting for mpv to report duration.
    pub(crate) buffering: bool,
    /// Seconds; 0 until known.
    pub(crate) duration: f64,
    /// 0 to 1; written from mpv's thread.
    pub(crate) progress: Live<f32>,
    pub(crate) elapsed: LiveText,
    pub(crate) seek_hover: SeekHover,
    /// 0 to 100 percent.
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    /// Fractional scroll remainder for trackpads.
    pub(crate) wheel_remainder: f32,
    pub(crate) shuffle: bool,
    pub(crate) repeat: RepeatMode,
    /// Seconds; 0 turns crossfade off.
    pub(crate) crossfade_seconds: f32,
    pub(crate) discord_presence: bool,
    /// Apply YouTube's loudness gain.
    pub(crate) normalize_volume: bool,
    /// Original order while shuffle is on.
    pub(super) shuffle_original: Option<Vec<Track>>,
    /// Target while a crossfade is pending or fading.
    crossfade_target: Option<(usize, Track)>,
    /// Invalidates an in-flight crossfade on user action.
    crossfade_token: Arc<AtomicU64>,
    /// Seconds as `f64` bits, written from mpv's thread.
    position: Arc<AtomicU64>,
    /// Bumped per play request to discard stale ones.
    request: Arc<AtomicU64>,
    /// Keeps an older load from landing after a newer request.
    load_lock: Arc<Mutex<()>>,
    /// True while dragging the seek bar.
    seeking: Arc<AtomicBool>,
    /// Crossfade seconds shared with the mpv event thread.
    crossfade_bits: Arc<AtomicU32>,
    /// Started track not yet reported as stopped.
    started: Option<String>,
    /// Stream retries started for the current track this play.
    retries: u32,
    /// A stream retry resolve and load is in flight.
    retrying: bool,
    /// Paused state to restore after a retry loads.
    retry_paused: Option<bool>,
    /// Request and seconds to seek to after a retry loads.
    pending_seek: Option<(u64, f64)>,
    /// Failure reported while a retry load was still in flight.
    deferred_failure: Option<f64>,
}

impl Default for Playback {
    fn default() -> Self {
        Self {
            queue: Vec::new(),
            current: None,
            paused: true,
            pending: false,
            buffering: false,
            duration: 0.0,
            progress: Live::new(0.0),
            elapsed: LiveText::new(""),
            seek_hover: SeekHover::default(),
            volume: Settings::default().volume,
            muted: false,
            wheel_remainder: 0.0,
            shuffle: false,
            repeat: RepeatMode::Off,
            crossfade_seconds: 0.0,
            discord_presence: true,
            normalize_volume: true,
            shuffle_original: None,
            crossfade_target: None,
            crossfade_token: Arc::default(),
            position: Arc::default(),
            request: Arc::default(),
            load_lock: Arc::default(),
            seeking: Arc::default(),
            crossfade_bits: Arc::default(),
            started: None,
            retries: 0,
            retrying: false,
            retry_paused: None,
            pending_seek: None,
            deferred_failure: None,
        }
    }
}

impl Playback {
    pub(crate) fn is_seeking(&self) -> bool {
        self.seeking.load(Ordering::Relaxed)
    }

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

    pub(crate) fn is_retrying(&self) -> bool {
        self.retrying
    }

    fn reset_retry(&mut self) {
        self.retries = 0;
        self.retrying = false;
        self.retry_paused = None;
        self.pending_seek = None;
        self.deferred_failure = None;
    }

    /// Reserves a retry for the current track and returns its request generation.
    fn begin_retry(&mut self) -> Option<u64> {
        if self.retries >= MAX_STREAM_RETRIES {
            return None;
        }
        self.retries += 1;
        Some(self.begin_request())
    }

    fn accept_retry_started(&mut self, request: u64) -> bool {
        if !self.is_current(request) {
            return false;
        }
        self.retrying = false;
        if self.retry_paused == Some(false) {
            self.retry_paused = None;
        }
        true
    }

    fn accept_retry_failed(&mut self, request: u64) -> bool {
        if !self.is_current(request) {
            return false;
        }
        self.retrying = false;
        true
    }

    pub(super) fn set_crossfade_seconds(&mut self, seconds: f32) {
        let seconds = clamp_crossfade(seconds);
        self.crossfade_seconds = seconds;
        self.crossfade_bits.store(seconds.to_bits(), Ordering::Relaxed);
    }

    fn begin_request(&mut self) -> u64 {
        self.request.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn is_current(&self, request: u64) -> bool {
        self.request.load(Ordering::SeqCst) == request
    }

    fn current(latest: &AtomicU64, request: u64) -> bool {
        latest.load(Ordering::SeqCst) == request
    }

    /// Shows a track without loading it until Play.
    pub(super) fn set_pending(&mut self, track: &Track) {
        self.queue = vec![track.clone()];
        self.current = Some(0);
        self.paused = true;
        self.pending = true;
        self.buffering = false;
        self.duration = track.duration.map(f64::from).unwrap_or(0.0);
        self.progress.snap(0.0);
        self.elapsed.set("0:00");
        self.set_position(0.0);
        self.started = None;
        self.crossfade_target = None;
        self.crossfade_token.fetch_add(1, Ordering::SeqCst);
        self.seeking.store(false, Ordering::Relaxed);
        self.reset_retry();
        self.shuffle_original = self.shuffle.then(|| self.queue.clone());
        self.begin_request();
    }

    /// Returns the pending track and clears the pending flag.
    pub(crate) fn pending_start(&mut self) -> Option<usize> {
        if !self.pending {
            return None;
        }
        self.pending = false;
        self.current
    }

    fn accept_started(&mut self, request: u64, track_id: String) -> bool {
        if !self.is_current(request) {
            return false;
        }
        self.started = Some(track_id);
        true
    }

    fn accept_failed(&mut self, request: u64) -> bool {
        if !self.is_current(request) {
            return false;
        }
        self.buffering = false;
        true
    }

    fn take_started(&mut self) -> Option<String> {
        self.started.take()
    }

    fn next_track_index(&self, ended: bool) -> Option<usize> {
        let current = self.current?;
        let len = self.queue.len();
        if len == 0 {
            return None;
        }
        if ended && self.repeat == RepeatMode::One {
            return Some(current);
        }
        if current + 1 < len {
            Some(current + 1)
        } else if self.repeat == RepeatMode::All {
            Some(0)
        } else {
            None
        }
    }

    fn crossfade_next_index(&self) -> Option<usize> {
        let current = self.current?;
        let len = self.queue.len();
        if len == 0 {
            return None;
        }
        if current + 1 < len {
            Some(current + 1)
        } else if self.repeat == RepeatMode::All {
            Some(0)
        } else {
            None
        }
    }
}

impl State {
    /// Writes mpv's position into `Live` values so only the bar redraws.
    pub(super) fn player_events(&self) -> impl FnMut(PlayerEvent) + Send + 'static {
        let (progress, elapsed) = (self.playback.progress.clone(), self.playback.elapsed.clone());
        let move_knob = self.playback.seek_hover.knob_mover();
        let position = Arc::clone(&self.playback.position);
        let request = Arc::clone(&self.playback.request);
        let seeking = Arc::clone(&self.playback.seeking);
        let crossfade_bits = Arc::clone(&self.playback.crossfade_bits);
        let handle = self.handle.clone();
        let (mut duration, mut shown_second) = (0.0, u32::MAX);
        let mut last_request = request.load(Ordering::SeqCst);
        let mut crossfade_notified = false;
        move |event| match event {
            PlayerEvent::Position(t) => {
                let current_request = request.load(Ordering::SeqCst);
                if current_request != last_request {
                    last_request = current_request;
                    duration = 0.0;
                    shown_second = u32::MAX;
                    crossfade_notified = false;
                }
                if seeking.load(Ordering::Relaxed) {
                    return;
                }
                position.store(t.to_bits(), Ordering::Relaxed);
                if duration > 0.0 {
                    let fraction = (t / duration).clamp(0.0, 1.0) as f32;
                    progress.set(fraction);
                    move_knob(fraction);
                }
                let second = t as u32;
                if second != shown_second {
                    shown_second = second;
                    elapsed.set(format_duration(second).as_str());
                }
                if duration > 0.0 && !crossfade_notified {
                    let crossfade = f64::from(f32::from_bits(crossfade_bits.load(Ordering::Relaxed)));
                    if crossfade > 0.0 && t >= (duration - crossfade).max(0.0) {
                        crossfade_notified = true;
                        handle.update(|s, _| s.maybe_start_crossfade());
                    }
                }
            }
            PlayerEvent::Duration(d) => {
                duration = d;
                handle.update(move |s, _| {
                    s.playback.duration = d;
                    s.playback.buffering = false;
                    if !s.playback.retrying {
                        s.apply_pending_seek();
                    }
                    s.publish_now_playing();
                    s.publish_playback();
                    s.publish_discord();
                });
            }
            PlayerEvent::Paused(paused) => handle.update(move |s, _| {
                if let Some(target) = s.playback.retry_paused.take()
                    && paused != target
                {
                    if let Some(player) = s.player() {
                        player.toggle_pause().ok();
                    }
                    return;
                }
                s.playback.paused = paused;
                s.publish_playback();
                s.publish_discord();
            }),
            PlayerEvent::Ended => handle.update(|s, _| {
                if s.sleep_end_of_track() {
                    return;
                }
                if s.playback.duration > 0.0 {
                    s.playback.set_position(s.playback.duration);
                }
                s.advance(true);
            }),
            PlayerEvent::EndedEarly { position } => {
                let event_request = request.load(Ordering::SeqCst);
                handle.update(move |s, _| {
                    if !s.playback.is_current(event_request) {
                        return;
                    }
                    if s.playback.retrying {
                        s.playback.deferred_failure = Some(position);
                        return;
                    }
                    s.retry_or_advance(position);
                });
            }
            PlayerEvent::Failed => {
                let event_request = request.load(Ordering::SeqCst);
                handle.update(move |s, _| {
                    if !s.playback.is_current(event_request) {
                        return;
                    }
                    let position = s.playback.position();
                    if s.playback.retrying {
                        s.playback.deferred_failure = Some(position);
                        return;
                    }
                    s.retry_or_advance(position);
                });
            }
            PlayerEvent::Switched => {
                duration = 0.0;
                shown_second = u32::MAX;
                crossfade_notified = false;
                handle.update(|s, _| s.finish_crossfade());
            }
        }
    }

    fn report_current_stopped(&mut self, ended: bool) {
        let Some(track_id) = self.playback.take_started() else { return };
        let seconds =
            if ended { self.playback.duration.max(self.playback.position()) } else { self.playback.position() };
        let Some(client) = self.client() else { return };
        spawn("ytm-report", move || client.streams().report_stopped(&track_id, seconds));
    }

    /// Plays a track followed by its radio.
    pub(crate) fn play_from_browse(&mut self, index: usize) {
        let Some(track) = self.browse.tracks.get(index).cloned() else { return };
        self.play_tracks(vec![track], 0, true);
    }

    pub(crate) fn play_track(&mut self, track: Track) {
        self.play_tracks(vec![track], 0, true);
    }

    /// Plays `tracks` from `index`; `with_radio` appends the track's radio.
    pub(crate) fn play_tracks(&mut self, tracks: Vec<Track>, index: usize, with_radio: bool) {
        let Some(track) = tracks.get(index).cloned() else { return };
        self.handoff.user_picked = true;
        self.report_current_stopped(false);
        self.playback.crossfade_target = None;
        self.playback.crossfade_token.fetch_add(1, Ordering::SeqCst);
        if !with_radio {
            let mut queue = tracks;
            if self.playback.shuffle {
                self.playback.shuffle_original = Some(queue.clone());
                shuffle_upcoming(&mut queue, Some(index), seed());
            } else {
                self.playback.shuffle_original = None;
            }
            self.playback.queue = queue;
            self.start_track(index);
            return;
        }
        self.playback.queue = vec![track.clone()];
        self.playback.shuffle_original = self.playback.shuffle.then(|| vec![track.clone()]);
        self.start_track(0);
        let (Some(client), handle) = (self.client(), self.handle.clone()) else { return };
        spawn("ytm-radio", move || {
            let Ok(radio) = client.catalog().radio(&track.id) else { return };
            handle.update(move |s, _| {
                if s.playback.queue.first().is_some_and(|t| t.id == track.id) {
                    s.append_radio(radio.into_iter().filter(|t| t.id != track.id).collect());
                    s.prefetch_next();
                }
            });
        });
    }

    /// Appends radio tracks, keeping the shuffle restore order.
    fn append_radio(&mut self, tracks: Vec<Track>) {
        if tracks.is_empty() {
            return;
        }
        if self.playback.shuffle {
            let Some(original) = self.playback.shuffle_original.as_mut() else {
                self.playback.shuffle_original = Some(self.playback.queue.clone());
                self.playback.shuffle_original.as_mut().unwrap().extend(tracks.clone());
                let mut shuffled = tracks;
                shuffle_tracks(&mut shuffled, seed());
                self.playback.queue.extend(shuffled);
                return;
            };
            original.extend(tracks.iter().cloned());
            let mut shuffled = tracks;
            shuffle_tracks(&mut shuffled, seed());
            self.playback.queue.extend(shuffled);
        } else {
            self.playback.queue.extend(tracks);
        }
    }

    pub(crate) fn play_at(&mut self, index: usize) {
        self.handoff.user_picked = true;
        self.start_track(index);
    }

    fn start_track(&mut self, index: usize) {
        self.report_current_stopped(false);
        let (Some(client), Some(player)) = (self.client(), self.player().cloned()) else { return };
        let Some(track) = self.playback.queue.get(index).cloned() else { return };
        self.fetch_artwork(track.cover.iter().cloned().collect());
        let playback = &mut self.playback;
        playback.current = Some(index);
        playback.pending = false;
        playback.started = None;
        playback.buffering = true;
        playback.duration = 0.0;
        playback.progress.snap(0.0);
        playback.elapsed.set("0:00");
        playback.set_position(0.0);
        playback.crossfade_target = None;
        playback.crossfade_token.fetch_add(1, Ordering::SeqCst);
        playback.seeking.store(false, Ordering::Relaxed);
        playback.reset_retry();
        let request = playback.begin_request();
        let latest = Arc::clone(&playback.request);
        let load_lock = Arc::clone(&playback.load_lock);
        self.error = None;
        self.publish_now_playing();
        self.publish_discord();

        let handle = self.handle.clone();
        let normalize = self.playback.normalize_volume;
        spawn("ytm-play", move || {
            let streams = client.streams();
            let played = streams.resolve_with_source(&track.id).and_then(|(mut stream, source)| {
                if !Playback::current(&latest, request) {
                    return Ok(source);
                }
                stream.gain_db = normalize_gain(stream.gain_db, normalize);
                {
                    let _loading = load_lock.lock().unwrap_or_else(|err| err.into_inner());
                    if !Playback::current(&latest, request) {
                        return Ok(source);
                    }
                    player.load(&stream)?;
                }
                if !Playback::current(&latest, request) {
                    return Ok(source);
                }
                streams.keep(&track.id);
                if !Playback::current(&latest, request) {
                    return Ok(source);
                }
                client.library().record_play(&track)?;
                Ok(source)
            });
            match played {
                Ok(source) if latest.load(Ordering::SeqCst) == request => {
                    let started_id = track.id;
                    let report_id = started_id.clone();
                    let report_client = Arc::clone(&client);
                    let report_latest = Arc::clone(&latest);
                    handle.update_if(move |s, _| {
                        if !s.playback.accept_started(request, started_id.clone()) {
                            return false;
                        }
                        s.prefetch_next();
                        spawn("ytm-report-start", move || {
                            if report_latest.load(Ordering::SeqCst) == request {
                                report_client.streams().report_started(&report_id);
                            }
                        });
                        source == StreamSource::Network && std::mem::take(&mut s.offline)
                    });
                }
                Ok(_) => {}
                Err(err) => {
                    if latest.load(Ordering::SeqCst) != request {
                        return;
                    }
                    let offline = err.is_offline();
                    handle.update_if(move |s, _| {
                        if !s.playback.accept_failed(request) {
                            return false;
                        }
                        if offline {
                            s.offline = true;
                        }
                        s.retry_or_advance(0.0);
                        true
                    });
                }
            }
        });
    }

    /// Re-resolves the current stream and reloads it at `position`, or advances after two retries.
    fn retry_or_advance(&mut self, position: f64) {
        if self.playback.retrying {
            return;
        }
        self.playback.deferred_failure = None;
        let (Some(client), Some(player)) = (self.client(), self.player().cloned()) else { return };
        let Some(index) = self.playback.current else { return };
        let Some(track) = self.playback.queue.get(index).cloned() else { return };
        let position = if position.is_finite() { position.max(0.0) } else { self.playback.position() };
        let Some(request) = self.playback.begin_retry() else {
            self.playback.retrying = false;
            self.playback.buffering = false;
            self.playback.retry_paused = None;
            self.playback.pending_seek = None;
            self.playback.crossfade_target = None;
            self.playback.crossfade_token.fetch_add(1, Ordering::SeqCst);
            let title = track.title;
            self.advance(false);
            self.error = Some(format!("Couldn't play {title}"));
            return;
        };
        if self.playback.retry_paused.is_none() {
            self.playback.retry_paused = Some(self.playback.paused);
        }
        self.playback.retrying = true;
        self.playback.buffering = true;
        self.playback.pending_seek = (position > 0.0).then_some((request, position));
        self.playback.crossfade_target = None;
        self.playback.crossfade_token.fetch_add(1, Ordering::SeqCst);
        self.playback.set_position(position);
        self.publish_playback();

        let handle = self.handle.clone();
        let latest = Arc::clone(&self.playback.request);
        let load_lock = Arc::clone(&self.playback.load_lock);
        let normalize = self.playback.normalize_volume;
        spawn("ytm-retry", move || {
            let streams = client.streams();
            streams.clear_memory_cache();
            let played = streams.resolve_with_source(&track.id).and_then(|(mut stream, source)| {
                if !Playback::current(&latest, request) {
                    return Ok(source);
                }
                stream.gain_db = normalize_gain(stream.gain_db, normalize);
                {
                    let _loading = load_lock.lock().unwrap_or_else(|err| err.into_inner());
                    if !Playback::current(&latest, request) {
                        return Ok(source);
                    }
                    player.load(&stream)?;
                }
                if !Playback::current(&latest, request) {
                    return Ok(source);
                }
                streams.keep(&track.id);
                if !Playback::current(&latest, request) {
                    return Ok(source);
                }
                Ok(source)
            });
            match played {
                Ok(_) if latest.load(Ordering::SeqCst) == request => {
                    handle.update_if(move |s, _| {
                        if !s.playback.accept_retry_started(request) {
                            return false;
                        }
                        if let Some(failed_at) = s.playback.deferred_failure.take() {
                            s.retry_or_advance(failed_at);
                            return true;
                        }
                        s.apply_pending_seek();
                        true
                    });
                }
                Ok(_) => {}
                Err(_) => {
                    if latest.load(Ordering::SeqCst) != request {
                        return;
                    }
                    handle.update_if(move |s, _| {
                        if !s.playback.accept_retry_failed(request) {
                            return false;
                        }
                        s.retry_or_advance(position);
                        true
                    });
                }
            }
        });
    }

    fn apply_pending_seek(&mut self) {
        let Some((request, position)) = self.playback.pending_seek else { return };
        if !self.playback.is_current(request) {
            self.playback.pending_seek = None;
            return;
        }
        let Some(player) = self.player().cloned() else { return };
        let duration = self.playback.duration;
        let target = if duration > 0.0 { position.clamp(0.0, duration) } else { position.max(0.0) };
        if player.seek(target).is_ok() {
            self.playback.pending_seek = None;
            self.playback.set_position(target);
            if duration > 0.0 {
                let fraction = (target / duration).clamp(0.0, 1.0) as f32;
                self.set_progress(fraction);
                self.playback.elapsed.set(format_duration(target as u32).as_str());
            }
            self.publish_playback();
            self.publish_discord();
        }
    }

    /// Next track; repeat all wraps, repeat one still skips.
    pub(crate) fn next(&mut self) {
        self.handoff.user_picked = true;
        self.advance(false);
    }

    fn advance(&mut self, ended: bool) {
        match self.playback.next_track_index(ended) {
            Some(index) => {
                self.report_current_stopped(ended);
                self.start_track(index);
            }
            None => {
                self.report_current_stopped(ended);
                self.stop_player();
            }
        }
    }

    /// Starts crossfade; skipped for repeat one, same track, or same album.
    fn maybe_start_crossfade(&mut self) {
        if self.playback.crossfade_target.is_some()
            || self.playback.pending
            || self.playback.retrying
            || self.playback.pending_seek.is_some()
        {
            return;
        }
        if self.sleep_blocks_crossfade() {
            return;
        }
        if self.playback.repeat == RepeatMode::One {
            return;
        }
        let seconds = f64::from(self.playback.crossfade_seconds);
        if seconds <= 0.0 {
            return;
        }
        let Some(current_index) = self.playback.current else { return };
        let Some(current_track) = self.playback.queue.get(current_index).cloned() else { return };
        let Some(next_index) = self.playback.crossfade_next_index() else { return };
        let Some(next_track) = self.playback.queue.get(next_index).cloned() else { return };
        if next_track.id == current_track.id || same_album(&current_track, &next_track) {
            return;
        }
        let (Some(client), Some(player)) = (self.client(), self.player().cloned()) else { return };
        let token = self.playback.crossfade_token.fetch_add(1, Ordering::SeqCst) + 1;
        let tokens = Arc::clone(&self.playback.crossfade_token);
        self.playback.crossfade_target = Some((next_index, next_track.clone()));
        let handle = self.handle.clone();
        let track_id = next_track.id.clone();
        let title = next_track.title.clone();
        let normalize = self.playback.normalize_volume;
        spawn("ytm-crossfade", move || {
            let streams = client.streams();
            let loaded = streams.resolve(&track_id).and_then(|mut stream| {
                if tokens.load(Ordering::SeqCst) != token {
                    return Ok(());
                }
                stream.gain_db = normalize_gain(stream.gain_db, normalize);
                player.crossfade_to(&stream, seconds)?;
                streams.keep(&track_id);
                Ok(())
            });
            if let Err(err) = loaded {
                eprintln!("ytm: couldn't crossfade to {title}: {err}");
                handle.update(move |s, _| {
                    if tokens.load(Ordering::SeqCst) == token
                        && s.playback.crossfade_target.as_ref().is_some_and(|(_, t)| t.id == track_id)
                    {
                        s.playback.crossfade_target = None;
                    }
                });
            }
        });
    }

    /// Crossfade finished: move queue pointer and report tracks.
    fn finish_crossfade(&mut self) {
        let Some((stored_index, track)) = self.playback.crossfade_target.take() else { return };
        self.report_current_stopped(true);
        let index = if self.playback.queue.get(stored_index).is_some_and(|t| t.id == track.id) {
            stored_index
        } else if let Some(index) = self.playback.queue.iter().position(|t| t.id == track.id) {
            index
        } else {
            self.playback.queue.push(track.clone());
            self.playback.queue.len() - 1
        };
        let playback = &mut self.playback;
        playback.current = Some(index);
        playback.pending = false;
        playback.started = Some(track.id.clone());
        playback.buffering = false;
        playback.duration = 0.0;
        playback.progress.snap(0.0);
        playback.elapsed.set("0:00");
        playback.set_position(0.0);
        playback.reset_retry();
        self.fetch_artwork(track.cover.iter().cloned().collect());
        self.publish_now_playing();
        self.publish_playback();
        self.publish_discord();
        if let Some(client) = self.client() {
            let id = track.id.clone();
            spawn("ytm-crossfade-start", move || {
                let streams = client.streams();
                streams.keep(&id);
                streams.report_started(&id);
                client.library().record_play(&track).ok();
            });
        }
        self.prefetch_next();
    }

    /// Stops playback, keeps the queue.
    pub(crate) fn stop(&mut self) {
        self.report_current_stopped(false);
        self.stop_player();
    }

    fn stop_player(&mut self) {
        self.playback.request.fetch_add(1, Ordering::SeqCst);
        let load_lock = Arc::clone(&self.playback.load_lock);
        {
            let _loading = load_lock.lock().unwrap_or_else(|err| err.into_inner());
            if let Some(player) = self.player() {
                player.stop().ok();
            }
        }
        let playback = &mut self.playback;
        playback.current = None;
        playback.pending = false;
        playback.started = None;
        playback.buffering = false;
        playback.duration = 0.0;
        playback.progress.snap(0.0);
        playback.elapsed.set("");
        playback.set_position(0.0);
        playback.crossfade_target = None;
        playback.crossfade_token.fetch_add(1, Ordering::SeqCst);
        playback.seeking.store(false, Ordering::Relaxed);
        playback.reset_retry();
        self.publish_playback();
        self.publish_discord();
    }

    pub(crate) fn previous(&mut self) {
        if let Some(i) = self.playback.current {
            self.handoff.user_picked = true;
            self.start_track(i.saturating_sub(1));
        }
    }

    pub(crate) fn toggle_pause(&mut self) {
        if let Some(index) = self.playback.pending_start() {
            self.handoff.user_picked = true;
            self.start_track(index);
            return;
        }
        if let Some(player) = self.player() {
            player.toggle_pause().ok();
        }
    }

    pub(super) fn seek_forward(&mut self) {
        self.seek_by(SEEK_STEP_SECONDS);
    }

    pub(super) fn seek_back(&mut self) {
        self.seek_by(-SEEK_STEP_SECONDS);
    }

    pub(super) fn seek_by(&mut self, seconds: f64) {
        self.seek_to(self.playback.position() + seconds);
    }

    pub(super) fn seek_to(&mut self, seconds: f64) {
        let Some(player) = self.player().cloned() else { return };
        if self.playback.now_playing().is_none() {
            return;
        }
        if !seconds.is_finite() {
            return;
        }
        if self.playback.crossfade_target.take().is_some() {
            self.playback.crossfade_token.fetch_add(1, Ordering::SeqCst);
        }
        let duration = if self.playback.duration > 0.0 { self.playback.duration } else { f64::MAX };
        let target = seconds.clamp(0.0, duration);
        if player.seek(target).is_ok() {
            // Update media widgets before mpv's next tick.
            self.playback.set_position(target);
            if self.playback.duration > 0.0 {
                let fraction = (target / self.playback.duration).clamp(0.0, 1.0) as f32;
                self.set_progress(fraction);
                self.playback.elapsed.set(format_duration(target as u32).as_str());
            }
            self.publish_playback();
            self.publish_discord();
        }
    }

    /// Previews seek target in Live values without a view rebuild.
    fn set_progress(&self, fraction: f32) {
        self.playback.progress.set(fraction);
        (self.playback.seek_hover.knob_mover())(fraction);
    }

    pub(crate) fn set_scene_seek_hover(&mut self, x: f32, width: f32) {
        self.playback.seek_hover.active = true;
        let hover = &self.playback.seek_hover;
        hover.set_width(width);
        let fraction = (x / width).clamp(0.0, 1.0);
        hover.pointer.set([x, 0.0]);
        hover.pointer_fraction.set(fraction);
        hover.time.set(format_duration((f64::from(fraction) * self.playback.duration) as u32).as_str());
        self.set_progress(self.playback.progress.get());
    }

    pub(crate) fn seek_hover_change(&mut self, inside: bool) {
        self.playback.seek_hover.active = inside;
    }

    /// Updates the hover marker without running `view`.
    pub(crate) fn seek_hover_move(&mut self, x: f32, width: f32, tx: &mut Tx) {
        let hover = &self.playback.seek_hover;
        hover.set_width(width);
        let fraction = if width > 0.0 { (x / width).clamp(0.0, 1.0) } else { 0.0 };
        hover.pointer.set([fraction * width, 0.0]);
        hover.pointer_fraction.set(fraction);
        let duration = self.playback.duration;
        let label =
            if duration > 0.0 { format_duration((f64::from(fraction) * duration) as u32) } else { String::new() };
        hover.time.set(label.as_str());
        self.set_progress(self.playback.progress.get());
        tx.live_only();
    }

    pub(crate) fn seek_drag(&mut self, drag: &mut Drag, tx: &mut Tx) {
        if self.playback.now_playing().is_none() {
            return;
        }
        self.playback.seek_hover.set_width(drag.w);
        let duration = self.playback.duration;
        let usable = duration > 0.0 && drag.w > 0.0;
        let fraction = if usable { (drag.x / drag.w).clamp(0.0, 1.0) } else { 0.0 };
        match drag.phase {
            Phase::Down | Phase::Move => {
                if !usable {
                    return;
                }
                self.playback.seeking.store(true, Ordering::Relaxed);
                self.set_progress(fraction);
                let preview = f64::from(fraction) * duration;
                self.playback.elapsed.set(format_duration(preview as u32).as_str());
                tx.live_only();
            }
            Phase::Up => {
                self.playback.seeking.store(false, Ordering::Relaxed);
                if drag.cancelled() || !usable {
                    if duration > 0.0 {
                        let position = self.playback.position().clamp(0.0, duration);
                        self.set_progress((position / duration) as f32);
                        self.playback.elapsed.set(format_duration(position as u32).as_str());
                    }
                    tx.live_only();
                    return;
                }
                let target = f64::from(fraction) * duration;
                self.set_progress(fraction);
                self.playback.elapsed.set(format_duration(target as u32).as_str());
                self.seek_to(target);
                tx.live_only();
            }
        }
    }

    pub(crate) fn seek_key(&mut self, ev: &KeyEvent) -> bool {
        let step = if ev.mods.shift { 30.0 } else { SLIDER_KEY_STEP_SECONDS };
        match ev.key {
            Key::Left => self.seek_by(-step),
            Key::Right => self.seek_by(step),
            Key::Home => self.seek_to(0.0),
            Key::End => self.seek_to(self.playback.duration),
            Key::PageUp => self.seek_by(-step * 6.0),
            Key::PageDown => self.seek_by(step * 6.0),
            _ => return false,
        }
        true
    }

    /// Sets the slider from assistive technology, 0 to 1.
    pub(crate) fn seek_fraction(&mut self, fraction: f64) {
        if self.playback.duration > 0.0 && fraction.is_finite() {
            self.seek_to(fraction.clamp(0.0, 1.0) * self.playback.duration);
        }
    }

    pub(crate) fn seek_step_fraction(&mut self, direction: i32) {
        if self.playback.duration > 0.0 {
            let position = self.playback.position();
            self.seek_to(position + f64::from(direction) * SLIDER_KEY_STEP_SECONDS);
        }
    }

    /// Toggles shuffle; current track stays, off restores original order.
    pub(crate) fn toggle_shuffle(&mut self) {
        let on = !self.playback.shuffle;
        if on {
            self.playback.shuffle_original = Some(self.playback.queue.clone());
            shuffle_upcoming(&mut self.playback.queue, self.playback.current, seed());
            self.playback.shuffle = true;
        } else {
            self.playback.shuffle = false;
            if let Some(original) = self.playback.shuffle_original.take() {
                let current = restore_order(&mut self.playback.queue, self.playback.current, original);
                self.playback.current = current;
            }
        }
        self.playback.crossfade_target = None;
        self.playback.crossfade_token.fetch_add(1, Ordering::SeqCst);
        self.save_playback_settings();
        self.publish_shuffle_repeat();
        self.prefetch_next();
    }

    pub(crate) fn cycle_repeat(&mut self) {
        self.set_repeat_mode(self.playback.repeat.next());
    }

    pub(crate) fn set_repeat_mode(&mut self, repeat: RepeatMode) {
        self.playback.repeat = repeat;
        self.save_playback_settings();
        self.publish_shuffle_repeat();
    }

    pub(crate) fn crossfade_slider(&mut self, seconds: f32, done: bool) {
        self.playback.set_crossfade_seconds(seconds);
        if done {
            self.save_playback_settings();
        }
    }

    pub(super) fn apply_playback_settings(&mut self, settings: &Settings) {
        self.playback.shuffle = settings.shuffle;
        self.playback.repeat = settings.repeat;
        self.playback.set_crossfade_seconds(settings.crossfade_seconds);
        self.playback.discord_presence = settings.discord_presence;
        self.playback.normalize_volume = settings.normalize_volume;
        self.apply_settings_values(settings);
        self.publish_shuffle_repeat();
    }

    pub(super) fn save_playback_settings(&self) {
        let mut settings = Settings::load();
        settings.shuffle = self.playback.shuffle;
        settings.repeat = self.playback.repeat;
        settings.crossfade_seconds = self.playback.crossfade_seconds;
        settings.discord_presence = self.playback.discord_presence;
        if let Err(err) = settings.save() {
            eprintln!("ytm: couldn't save settings: {err}");
        }
    }
}

fn normalize_gain(gain_db: f64, normalize: bool) -> f64 {
    if normalize { gain_db } else { 0.0 }
}

fn seed() -> u64 {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    nanos ^ (std::process::id() as u64).rotate_left(17)
}

/// Shuffles tracks after `current`, leaving current in place.
fn shuffle_upcoming(queue: &mut [Track], current: Option<usize>, seed: u64) {
    match current {
        Some(index) if index + 1 < queue.len() => shuffle_tracks(&mut queue[index + 1..], seed),
        Some(_) => {}
        None => shuffle_tracks(queue, seed),
    }
}

fn shuffle_tracks(tracks: &mut [Track], seed: u64) {
    let mut state = seed;
    for i in (1..tracks.len()).rev() {
        state = state.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        let j = ((state >> 33) as usize) % (i + 1);
        tracks.swap(i, j);
    }
}

/// Restores saved order; new tracks follow, current stays current.
pub(super) fn restore_order(queue: &mut Vec<Track>, current: Option<usize>, original: Vec<Track>) -> Option<usize> {
    let playing_id = current.and_then(|i| queue.get(i).map(|t| t.id.clone()));
    if same_track_multiset(queue, &original) {
        *queue = original;
    } else {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        for track in queue.iter() {
            *counts.entry(track.id.as_str()).or_default() += 1;
        }
        let mut restored = Vec::with_capacity(queue.len().max(original.len()));
        for track in &original {
            if let Some(count) = counts.get_mut(track.id.as_str())
                && *count > 0
            {
                *count -= 1;
                restored.push(track.clone());
            }
        }
        for track in queue.iter() {
            if let Some(count) = counts.get_mut(track.id.as_str())
                && *count > 0
            {
                *count -= 1;
                restored.push(track.clone());
            }
        }
        *queue = restored;
    }
    playing_id.map(|id| {
        let near = current.unwrap_or(0);
        queue
            .iter()
            .enumerate()
            .filter(|(_, track)| track.id == id)
            .min_by_key(|(index, _)| index.abs_diff(near))
            .map_or(near.min(queue.len().saturating_sub(1)), |(index, _)| index)
    })
}

fn same_track_multiset(a: &[Track], b: &[Track]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for track in a {
        *counts.entry(track.id.as_str()).or_default() += 1;
    }
    for track in b {
        let Some(count) = counts.get_mut(track.id.as_str()) else { return false };
        if *count == 0 {
            return false;
        }
        *count -= 1;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("Title {id}"),
            artists: "Artist".into(),
            artist_links: Vec::new(),
            album: None,
            album_id: None,
            duration: Some(180),
            cover: None,
        }
    }

    fn album_track(id: &str, artist: &str, album: Option<&str>) -> Track {
        Track { artists: artist.into(), album: album.map(str::to_owned), ..track(id) }
    }

    fn ids(queue: &[Track]) -> Vec<&str> {
        queue.iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn playing_a_pending_track_starts_it_at_its_index() {
        let mut playback = Playback::default();
        playback.set_pending(&track("phone"));
        assert!(playback.pending, "stays paused until Play");
        assert!(playback.paused);
        assert!(!playback.buffering);
        assert_eq!(playback.current, Some(0));
        assert_eq!(playback.queue.len(), 1);
        assert_eq!(playback.duration, 180.0);

        assert_eq!(playback.pending_start(), Some(0), "Play starts the pending track");
        assert!(!playback.pending);
        assert_eq!(playback.pending_start(), None, "a loaded track toggles mpv instead");
    }

    #[test]
    fn pending_track_has_no_reported_play_until_loaded() {
        let mut playback = Playback::default();
        playback.set_pending(&track("phone"));
        assert!(playback.take_started().is_none());
    }

    #[test]
    fn shuffle_keeps_the_current_track_and_restore_returns_the_original_order() {
        let mut queue: Vec<Track> = ["a", "b", "c", "d", "e", "f"].into_iter().map(track).collect();
        let original = queue.clone();
        shuffle_upcoming(&mut queue, Some(1), 42);
        assert_eq!(ids(&queue)[..2], ["a", "b"], "played prefix and current stay");
        let mut upcoming = ids(&queue)[2..].to_vec();
        upcoming.sort_unstable();
        assert_eq!(upcoming, ["c", "d", "e", "f"], "all upcoming tracks remain");
        assert_ne!(ids(&queue)[2..], ["c", "d", "e", "f"], "with a fixed seed it reorders");

        let restored = restore_order(&mut queue, Some(1), original.clone());
        assert_eq!(ids(&queue), ids(&original));
        assert_eq!(restored, Some(1));
    }

    #[test]
    fn restore_follows_the_current_track_after_shuffle_advances() {
        let mut queue: Vec<Track> = ["a", "b", "c", "d"].into_iter().map(track).collect();
        let original = queue.clone();
        shuffle_upcoming(&mut queue, Some(0), 7);
        let next_track = queue[1].clone();
        queue.swap(2, 3);
        let restored = restore_order(&mut queue, Some(1), original.clone());
        let position = restored.expect("current position");
        assert_eq!(queue[position].id, next_track.id);
        assert_eq!(ids(&queue), ids(&original));
    }

    #[test]
    fn repeat_modes_move_and_wrap_at_track_end() {
        let mut playback = Playback {
            queue: vec![track("a"), track("b")],
            current: Some(1),
            repeat: RepeatMode::Off,
            ..Playback::default()
        };
        assert_eq!(playback.next_track_index(true), None);
        assert_eq!(playback.next_track_index(false), None);

        playback.repeat = RepeatMode::All;
        assert_eq!(playback.next_track_index(true), Some(0));
        assert_eq!(playback.next_track_index(false), Some(0));

        playback.repeat = RepeatMode::One;
        assert_eq!(playback.next_track_index(true), Some(1), "track end repeats");
        assert_eq!(playback.next_track_index(false), None, "repeat one does not wrap manual next");
        playback.current = Some(0);
        playback.repeat = RepeatMode::One;
        assert_eq!(playback.next_track_index(false), Some(1), "manual next moves on with repeat one");
    }

    #[test]
    fn spin_up_skips_same_album_and_same_track() {
        let mut playback = Playback {
            queue: vec![
                album_track("a", "Daft Punk", Some("Discovery")),
                album_track("b", "Daft Punk", Some("Discovery")),
                album_track("c", "Justice", Some("Cross")),
            ],
            current: Some(0),
            ..Playback::default()
        };
        let next = playback.queue.get(1).unwrap();
        assert!(same_album(&playback.queue[0], next));
        assert!(!same_album(next, &playback.queue[2]));
        playback.current = Some(2);
        playback.repeat = RepeatMode::Off;
        assert_eq!(playback.crossfade_next_index(), None);
        playback.repeat = RepeatMode::All;
        assert_eq!(playback.crossfade_next_index(), Some(0));
    }

    #[test]
    fn normalize_volume_on_keeps_gain_and_off_drops_it() {
        assert_eq!(normalize_gain(-4.5, true), -4.5);
        assert_eq!(normalize_gain(-4.5, false), 0.0);
        assert_eq!(normalize_gain(0.0, true), 0.0);
    }

    #[test]
    fn stale_play_requests_do_not_load_accept_started_report_or_set_errors() {
        let mut playback = Playback::default();
        let first = playback.begin_request();
        playback.buffering = true;
        let second = playback.begin_request();
        assert!(!playback.is_current(first));
        assert!(playback.is_current(second));
        assert!(!playback.accept_started(first, "old".into()));
        assert!(playback.take_started().is_none(), "stale request must not mark the started track");
        assert!(!playback.accept_failed(first));
        assert!(playback.buffering, "stale failure must not clear buffering");
        assert!(playback.accept_failed(second));
        assert!(!playback.buffering);
        assert!(playback.accept_started(second, "new".into()));
        assert_eq!(playback.take_started().as_deref(), Some("new"));

        let inflight = playback.begin_request();
        playback.set_pending(&track("phone"));
        assert!(!playback.is_current(inflight), "picking up a pending track invalidates a play request");
    }

    #[test]
    fn restore_reconciles_tracks_added_while_shuffled() {
        let mut queue: Vec<Track> = ["a", "b", "c"].into_iter().map(track).collect();
        let original = queue.clone();
        shuffle_upcoming(&mut queue, Some(0), 9);
        queue.push(track("new"));
        let restored = restore_order(&mut queue, Some(0), original);
        assert_eq!(restored, Some(0));
        assert_eq!(ids(&queue)[0], "a");
        assert_eq!(ids(&queue)[3], "new");
    }

    #[test]
    fn retry_policy_allows_two_attempts_per_play() {
        let mut playback = Playback { queue: vec![track("a")], current: Some(0), ..Playback::default() };
        let first = playback.begin_retry().expect("first retry");
        let second = playback.begin_retry().expect("second retry");
        assert!(second > first, "each retry bumps the request generation");
        assert!(playback.begin_retry().is_none(), "third retry is refused");
        assert_eq!(playback.retries, 2);
    }

    #[test]
    fn new_track_resets_retry_attempts_and_state() {
        let mut playback = Playback { queue: vec![track("a")], current: Some(0), ..Playback::default() };
        assert!(playback.begin_retry().is_some());
        assert!(playback.begin_retry().is_some());
        assert!(playback.begin_retry().is_none(), "limit reached");
        playback.retrying = true;
        playback.retry_paused = Some(true);
        playback.pending_seek = Some((7, 30.0));

        playback.set_pending(&track("new"));
        assert_eq!(playback.retries, 0, "a new track gets a fresh retry budget");
        assert!(!playback.retrying);
        assert!(playback.retry_paused.is_none());
        assert!(playback.pending_seek.is_none());
        assert!(playback.begin_retry().is_some());
        assert!(playback.begin_retry().is_some());
        assert!(playback.begin_retry().is_none());

        playback.reset_retry();
        assert_eq!(playback.retries, 0);
        assert!(playback.begin_retry().is_some());
    }

    #[test]
    fn stale_retry_generation_is_ignored() {
        let mut playback = Playback { queue: vec![track("a")], current: Some(0), ..Playback::default() };
        let stale = playback.begin_retry().expect("first attempt");
        playback.retrying = true;
        let latest = playback.begin_request();
        assert!(!playback.is_current(stale), "starting another request invalidates the retry");
        assert!(playback.is_current(latest));
        assert!(!playback.accept_retry_started(stale), "stale success must not finish the retry");
        assert!(playback.retrying, "stale success leaves the current retry active");
        assert!(!playback.accept_retry_failed(stale), "stale failure must not schedule again");
        assert!(playback.retrying);
        assert!(playback.accept_retry_failed(latest));
        assert!(!playback.retrying);

        let next = playback.begin_retry().expect("second attempt");
        assert!(playback.accept_retry_started(next));
        assert!(!playback.retrying);
    }
}
