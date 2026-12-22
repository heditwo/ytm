use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use rune::{Drag, Key, KeyEvent, Live, LiveText, Phase, Tx};
use ytm_core::{PlayerEvent, RepeatMode, Settings, StreamSource, Track, clamp_crossfade, format_duration, same_album};

use super::{State, spawn};

pub(super) const SEEK_STEP_SECONDS: f64 = 10.0;
/// Step when the seek slider has keyboard focus.
const SLIDER_KEY_STEP_SECONDS: f64 = 5.0;

/// The queue and what mpv is doing with it.
pub(crate) struct Playback {
    pub(crate) queue: Vec<Track>,
    pub(crate) current: Option<usize>,
    pub(crate) paused: bool,
    /// A track picked up from the phone, shown but not loaded into mpv until Play.
    pub(crate) pending: bool,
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
    pub(crate) shuffle: bool,
    pub(crate) repeat: RepeatMode,
    /// Seconds; 0 turns crossfade off.
    pub(crate) crossfade_seconds: f32,
    /// Whether to show the current track on Discord.
    pub(crate) discord_presence: bool,
    /// Apply YouTube's loudness gain to streams; off plays them at their own level.
    pub(crate) normalize_volume: bool,
    /// Original order while shuffle is on.
    pub(super) shuffle_original: Option<Vec<Track>>,
    /// Next track index and track while a crossfade is pending or fading.
    crossfade_target: Option<(usize, Track)>,
    /// Invalidates an in-flight crossfade resolve or fade when the user takes over.
    crossfade_token: Arc<AtomicU64>,
    /// Seconds, as `f64` bits. Written from mpv's thread; read for system media controls.
    position: Arc<AtomicU64>,
    /// Incremented by each play request, so a slow one that a newer one replaced can tell.
    request: Arc<AtomicU64>,
    /// Serializes `player.load` and `player.stop` with the request check, so an older load
    /// cannot land after a newer request started.
    load_lock: Arc<Mutex<()>>,
    /// True while the seek bar is dragged, so mpv positions do not overwrite the preview.
    seeking: Arc<AtomicBool>,
    /// Crossfade seconds shared with the mpv event thread.
    crossfade_bits: Arc<AtomicU32>,
    /// The track whose started ping was reported, until it ends, is skipped or stops.
    started: Option<String>,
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

    /// Shows a track in the player bar without loading it into mpv, waiting for Play.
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
        self.shuffle_original = self.shuffle.then(|| self.queue.clone());
        self.begin_request();
    }

    /// Returns the pending track's index and clears the pending flag, on Play.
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

    /// Next index for an automatic transition at track end: honors repeat all.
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
    /// mpv reports the position about 15 times a second. Writing it into `Live` values redraws
    /// only the progress bar and the time.
    pub(super) fn player_events(&self) -> impl FnMut(PlayerEvent) + Send + 'static {
        let (progress, elapsed) = (self.playback.progress.clone(), self.playback.elapsed.clone());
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
                    progress.set((t / duration).clamp(0.0, 1.0) as f32);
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
                    s.publish_now_playing();
                    s.publish_playback();
                    s.publish_discord();
                });
            }
            PlayerEvent::Paused(paused) => handle.update(move |s, _| {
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
            PlayerEvent::Failed => handle.update(|s, _| {
                s.report_current_stopped(false);
                s.playback.buffering = false;
                s.playback.crossfade_target = None;
                s.error = Some("mpv could not play this track".into());
            }),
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

    /// Adds radio tracks to the queue, shuffled when shuffle is on, and keeps the original order
    /// for when shuffle turns off.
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
        let request = playback.begin_request();
        let latest = Arc::clone(&playback.request);
        let load_lock = Arc::clone(&playback.load_lock);
        self.error = None;
        self.publish_now_playing();
        self.publish_discord();

        let handle = self.handle.clone();
        let title = track.title.clone();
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
                        s.error = Some(format!("Could not play {title}: {err}"));
                        true
                    });
                }
            }
        });
    }

    /// Plays the next track in the queue. At the end, repeat all wraps to the first track and
    /// repeat one still moves on for a manual skip.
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

    /// Called once when the current track reaches its crossfade point. Skipped for repeat one,
    /// the same track, or the next track of the same album, which plays gapless instead.
    fn maybe_start_crossfade(&mut self) {
        if self.playback.crossfade_target.is_some() || self.playback.pending {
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
                eprintln!("ytm: could not crossfade to {title}: {err}");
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

    /// The crossfader swapped to the incoming track: move the queue pointer, report the old
    /// track as finished and the new one as started.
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

    /// Stops playback and keeps the queue.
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
            // mpv reports the new position on its next tick; tell media widgets now.
            self.playback.set_position(target);
            if self.playback.duration > 0.0 {
                let fraction = (target / self.playback.duration).clamp(0.0, 1.0) as f32;
                self.playback.progress.set(fraction);
                self.playback.elapsed.set(format_duration(target as u32).as_str());
            }
            self.publish_playback();
            self.publish_discord();
        }
    }

    /// Dragging the seek bar previews the target position in the Live values without a view
    /// rebuild, and seeks on release.
    pub(crate) fn seek_drag(&mut self, drag: &mut Drag, tx: &mut Tx) {
        if self.playback.now_playing().is_none() {
            return;
        }
        let duration = self.playback.duration;
        let usable = duration > 0.0 && drag.w > 0.0;
        let fraction = if usable { (drag.x / drag.w).clamp(0.0, 1.0) } else { 0.0 };
        match drag.phase {
            Phase::Down | Phase::Move => {
                if !usable {
                    return;
                }
                self.playback.seeking.store(true, Ordering::Relaxed);
                self.playback.progress.set(fraction);
                let preview = f64::from(fraction) * duration;
                self.playback.elapsed.set(format_duration(preview as u32).as_str());
                tx.live_only();
            }
            Phase::Up => {
                self.playback.seeking.store(false, Ordering::Relaxed);
                if drag.cancelled() || !usable {
                    if duration > 0.0 {
                        let position = self.playback.position().clamp(0.0, duration);
                        self.playback.progress.set((position / duration) as f32);
                        self.playback.elapsed.set(format_duration(position as u32).as_str());
                    }
                    tx.live_only();
                    return;
                }
                let target = f64::from(fraction) * duration;
                self.playback.progress.set(fraction);
                self.playback.elapsed.set(format_duration(target as u32).as_str());
                self.seek_to(target);
                tx.live_only();
            }
        }
    }

    /// Keys when the seek slider has focus.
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

    /// Assistive technology setting the slider to a fraction from 0 to 1.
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

    /// Turns shuffle on or off. Shuffling keeps the current track and shuffles the upcoming
    /// part; turning it off restores the original order and follows the current track.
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

    /// Cycles repeat: off -> all -> one -> off.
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
            eprintln!("ytm: could not save settings: {err}");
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

/// Fisher-Yates shuffle of the tracks after `current`, keeping the current track in place.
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

/// Restores the saved order. New tracks added while shuffled keep their relative order after the
/// restored tracks; the current track stays current.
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
}
