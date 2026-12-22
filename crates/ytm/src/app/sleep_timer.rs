//! Sleep timer: pauses playback after a set time or at the end of the current track.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use rune::{AppHandle, LiveText};

use super::State;

/// How often the ticker checks the timer and steps the fade.
pub(crate) const TICK: Duration = Duration::from_millis(100);
/// Seconds the volume fades out before playback pauses.
pub(crate) const FADE_SECONDS: f64 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum SleepMode {
    #[default]
    Off,
    Minutes(u32),
    EndOfTrack,
}

impl SleepMode {
    pub(crate) const LABELS: [&'static str; 6] = ["Off", "15 min", "30 min", "45 min", "60 min", "End of track"];

    pub(crate) const fn from_index(index: usize) -> Self {
        match index {
            1 => Self::Minutes(15),
            2 => Self::Minutes(30),
            3 => Self::Minutes(45),
            4 => Self::Minutes(60),
            5 => Self::EndOfTrack,
            _ => Self::Off,
        }
    }

    pub(crate) const fn index(self) -> usize {
        match self {
            Self::Off => 0,
            Self::Minutes(15) => 1,
            Self::Minutes(30) => 2,
            Self::Minutes(45) => 3,
            Self::Minutes(60) => 4,
            Self::Minutes(_) | Self::EndOfTrack => 5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SleepAction {
    Idle,
    StartFade,
    Fade,
    Finish,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct SleepTimer {
    mode: SleepMode,
    deadline: Option<Instant>,
    fade_started: Option<Instant>,
}

impl SleepTimer {
    pub(crate) fn mode(&self) -> SleepMode {
        self.mode
    }

    pub(crate) fn is_active(&self) -> bool {
        self.mode != SleepMode::Off
    }

    pub(crate) fn is_fading(&self) -> bool {
        self.fade_started.is_some()
    }

    pub(crate) fn set(&mut self, mode: SleepMode, now: Instant) {
        self.mode = mode;
        self.fade_started = None;
        self.deadline = match mode {
            SleepMode::Minutes(minutes) => Some(now + Duration::from_secs(u64::from(minutes) * 60)),
            SleepMode::Off | SleepMode::EndOfTrack => None,
        };
    }

    /// Snapshot helper: sets a countdown whose remaining time is exactly the given duration.
    pub(crate) fn set_remaining(&mut self, mode: SleepMode, now: Instant, remaining: Duration) {
        self.set(mode, now);
        if matches!(mode, SleepMode::Minutes(_)) {
            self.deadline = Some(now + remaining);
        }
    }

    pub(crate) fn cancel(&mut self) {
        self.mode = SleepMode::Off;
        self.deadline = None;
        self.fade_started = None;
    }

    pub(crate) fn remaining(&self, now: Instant) -> Option<Duration> {
        self.deadline.map(|deadline| deadline.saturating_duration_since(now))
    }

    pub(crate) fn status_text(&self, now: Instant) -> String {
        match self.mode {
            SleepMode::Off => String::new(),
            SleepMode::Minutes(_) => {
                if self.is_fading() {
                    "Sleep timer: fading out…".into()
                } else {
                    let remaining = self.remaining(now).unwrap_or_default();
                    format!("Sleep in {}", format_remaining(remaining))
                }
            }
            SleepMode::EndOfTrack => {
                if self.is_fading() {
                    "Sleep timer: fading out…".into()
                } else {
                    "Sleep timer: end of track".into()
                }
            }
        }
    }

    pub(crate) fn tick(&mut self, now: Instant, playing: bool) -> SleepAction {
        if self.mode == SleepMode::Off {
            return SleepAction::Idle;
        }
        if let Some(started) = self.fade_started {
            if now.saturating_duration_since(started).as_secs_f64() >= FADE_SECONDS {
                self.cancel();
                return SleepAction::Finish;
            }
            return SleepAction::Fade;
        }
        match self.mode {
            SleepMode::Off => SleepAction::Idle,
            SleepMode::Minutes(_) => {
                let Some(deadline) = self.deadline else { return SleepAction::Idle };
                if now < deadline {
                    return SleepAction::Idle;
                }
                if playing {
                    self.fade_started = Some(now);
                    SleepAction::StartFade
                } else {
                    self.cancel();
                    SleepAction::Finish
                }
            }
            SleepMode::EndOfTrack => SleepAction::Idle,
        }
    }

    /// Called while a track plays with the time left in it. Starts the fade during the last
    /// FADE_SECONDS of the track.
    pub(crate) fn end_of_track_position(&mut self, remaining: Option<f64>, now: Instant) -> SleepAction {
        if self.mode != SleepMode::EndOfTrack {
            return SleepAction::Idle;
        }
        if self.fade_started.is_some() {
            return SleepAction::Fade;
        }
        if remaining.is_some_and(|left| left <= FADE_SECONDS) {
            self.fade_started = Some(now);
            return SleepAction::StartFade;
        }
        SleepAction::Idle
    }

    pub(crate) fn on_track_ended(&mut self) -> SleepAction {
        if self.mode == SleepMode::EndOfTrack {
            self.cancel();
            SleepAction::Finish
        } else {
            SleepAction::Idle
        }
    }
}

/// Volume percent during the sleep fade, from the user's volume down to zero.
pub(crate) fn fade_volume(base: f32, elapsed_secs: f64) -> f32 {
    if !elapsed_secs.is_finite() || elapsed_secs <= 0.0 {
        return base;
    }
    let progress = (elapsed_secs / FADE_SECONDS).clamp(0.0, 1.0) as f32;
    base * (1.0 - progress)
}

pub(crate) fn format_remaining(remaining: Duration) -> String {
    let seconds = remaining.as_secs() + u64::from(remaining.subsec_nanos() > 0);
    format!("{:02}:{:02}", seconds / 60, seconds % 60)
}

pub(crate) struct SleepUi {
    pub(crate) timer: SleepTimer,
    pub(crate) status: LiveText,
    ticking: Arc<AtomicBool>,
    /// The ticker thread parks while no timer runs, so an idle app gets no wakeups.
    ticker: std::sync::OnceLock<thread::Thread>,
    fade_from: f32,
    last_status: String,
}

impl Default for SleepUi {
    fn default() -> Self {
        Self {
            timer: SleepTimer::default(),
            status: LiveText::new(""),
            ticking: Arc::default(),
            ticker: std::sync::OnceLock::new(),
            fade_from: 0.0,
            last_status: String::new(),
        }
    }
}

impl SleepUi {
    fn set_ticking(&self, on: bool) {
        self.ticking.store(on, Ordering::Relaxed);
        if on && let Some(ticker) = self.ticker.get() {
            ticker.unpark();
        }
    }
}

impl State {
    pub(crate) fn start_sleep_ticker(&self) {
        let handle: AppHandle<State> = self.handle.clone();
        let ticking = Arc::clone(&self.sleep.ticking);
        let spawned = thread::Builder::new().name("ytm-sleep-tick".into()).spawn(move || {
            loop {
                if !ticking.load(Ordering::Relaxed) {
                    thread::park();
                    continue;
                }
                thread::sleep(TICK);
                let handle = handle.clone();
                handle.update_if(|s, _| s.sleep_tick(Instant::now()));
            }
        });
        if let Ok(ticker) = spawned {
            self.sleep.ticker.set(ticker.thread().clone()).ok();
        }
    }

    pub(super) fn sleep_blocks_crossfade(&self) -> bool {
        self.sleep.timer.mode() == SleepMode::EndOfTrack
    }

    pub(crate) fn set_sleep_mode(&mut self, mode: SleepMode) {
        let now = Instant::now();
        if self.sleep.timer.is_fading() {
            self.restore_sleep_volume();
        }
        self.sleep.timer.set(mode, now);
        self.sleep.set_ticking(mode != SleepMode::Off);
        self.publish_sleep_status(now);
    }

    /// Snapshot scene: shows a timer with a fixed remaining time and no ticking.
    pub(crate) fn set_scene_sleep(&mut self, mode: SleepMode, remaining: Duration) {
        let now = Instant::now();
        self.sleep.timer.set_remaining(mode, now, remaining);
        self.sleep.set_ticking(false);
        self.publish_sleep_status(now);
    }

    fn restore_sleep_volume(&self) {
        if let Some(player) = self.player() {
            let _ = player.set_volume(f64::from(self.playback.volume));
        }
    }

    fn publish_sleep_status(&mut self, now: Instant) {
        let text = self.sleep.timer.status_text(now);
        self.sleep.status.set(text.as_str());
        self.sleep.last_status = text;
    }

    fn sleep_tick(&mut self, now: Instant) -> bool {
        if !self.sleep.timer.is_active() {
            self.sleep.set_ticking(false);
            return false;
        }
        let playing = self.playback.now_playing().is_some() && !self.playback.paused && !self.playback.pending;
        let action = if self.sleep.timer.mode() == SleepMode::EndOfTrack {
            let duration = self.playback.duration;
            let remaining = (duration > 0.0).then(|| duration - self.playback.position());
            self.sleep.timer.end_of_track_position(remaining, now)
        } else {
            self.sleep.timer.tick(now, playing)
        };
        let mut changed = false;
        match action {
            SleepAction::Idle => {}
            SleepAction::StartFade => {
                self.sleep.fade_from = if self.playback.muted { 0.0 } else { self.playback.volume };
                self.apply_sleep_fade(now);
                changed = true;
            }
            SleepAction::Fade => self.apply_sleep_fade(now),
            SleepAction::Finish => {
                self.finish_sleep();
                changed = true;
            }
        }
        let text = self.sleep.timer.status_text(now);
        let status_changed = text != self.sleep.last_status;
        if status_changed {
            self.sleep.status.set(text.as_str());
            self.sleep.last_status = text;
        }
        changed || status_changed
    }

    fn apply_sleep_fade(&self, now: Instant) {
        let Some(player) = self.player() else { return };
        let elapsed =
            self.sleep.timer.fade_started.map_or(0.0, |start| now.saturating_duration_since(start).as_secs_f64());
        let volume = fade_volume(self.sleep.fade_from, elapsed);
        if let Err(err) = player.set_volume(f64::from(volume)) {
            eprintln!("ytm: could not fade volume for sleep timer: {err}");
        }
    }

    fn finish_sleep(&mut self) {
        if let Some(player) = self.player().cloned() {
            if self.playback.now_playing().is_some() && !self.playback.paused && !self.playback.pending {
                if let Err(err) = player.toggle_pause() {
                    eprintln!("ytm: could not pause for sleep timer: {err}");
                }
                self.playback.paused = true;
            }
            let _ = player.set_volume(f64::from(self.playback.volume));
        }
        self.sleep.timer.cancel();
        self.sleep.set_ticking(false);
        self.publish_sleep_status(Instant::now());
        self.publish_playback();
        self.publish_discord();
    }

    /// Called when mpv reports the current track ended. Returns true when the end-of-track
    /// sleep timer took the stop instead of advancing to the next track.
    pub(crate) fn sleep_end_of_track(&mut self) -> bool {
        if self.sleep.timer.mode() != SleepMode::EndOfTrack {
            return false;
        }
        self.sleep.timer.on_track_ended();
        self.sleep.set_ticking(false);
        self.publish_sleep_status(Instant::now());
        self.restore_sleep_volume();
        self.stop();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(base: Instant, secs: f64) -> Instant {
        base + Duration::from_secs_f64(secs)
    }

    #[test]
    fn timed_timer_counts_down_while_playing_and_fades_out_then_finishes() {
        let base = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(SleepMode::Minutes(15), base);
        assert_eq!(timer.mode(), SleepMode::Minutes(15));
        assert_eq!(timer.remaining(at(base, 0.0)), Some(Duration::from_secs(900)));
        assert_eq!(timer.status_text(base), "Sleep in 15:00");
        assert_eq!(timer.tick(at(base, 899.0), true), SleepAction::Idle);

        let deadline = at(base, 900.0);
        assert_eq!(timer.tick(deadline, true), SleepAction::StartFade);
        assert!(timer.is_fading());
        assert_eq!(timer.status_text(at(deadline, 1.0)), "Sleep timer: fading out…");
        assert_eq!(timer.tick(at(deadline, 5.0), true), SleepAction::Fade);
        assert_eq!(timer.tick(at(deadline, 9.9), true), SleepAction::Fade);
        assert_eq!(timer.tick(at(deadline, 10.0), true), SleepAction::Finish);
        assert_eq!(timer.mode(), SleepMode::Off);
        assert!(!timer.is_active());
        assert_eq!(timer.status_text(at(deadline, 10.0)), "");
    }

    #[test]
    fn timer_clears_without_fading_when_nothing_is_playing() {
        let base = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(SleepMode::Minutes(15), base);
        assert_eq!(timer.tick(at(base, 900.0), false), SleepAction::Finish);
        assert_eq!(timer.mode(), SleepMode::Off);
    }

    #[test]
    fn end_of_track_fades_in_the_last_ten_seconds_and_finishes_at_the_end() {
        let base = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(SleepMode::EndOfTrack, base);
        assert_eq!(timer.status_text(base), "Sleep timer: end of track");
        assert_eq!(timer.end_of_track_position(Some(120.0), base), SleepAction::Idle);
        assert_eq!(timer.end_of_track_position(Some(10.0), at(base, 110.0)), SleepAction::StartFade);
        assert_eq!(timer.end_of_track_position(Some(4.0), at(base, 116.0)), SleepAction::Fade);
        assert_eq!(timer.on_track_ended(), SleepAction::Finish);
        assert_eq!(timer.mode(), SleepMode::Off);
        assert_eq!(timer.on_track_ended(), SleepAction::Idle, "only fires once");
    }

    #[test]
    fn timed_timer_continues_across_track_ends() {
        let base = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(SleepMode::Minutes(30), base);
        assert_eq!(timer.on_track_ended(), SleepAction::Idle);
        assert_eq!(timer.mode(), SleepMode::Minutes(30));
    }

    #[test]
    fn setting_or_cancelling_resets_the_fade_and_deadline() {
        let base = Instant::now();
        let mut timer = SleepTimer::default();
        timer.set(SleepMode::Minutes(15), base);
        timer.tick(at(base, 900.0), true);
        assert!(timer.is_fading());
        timer.set(SleepMode::Minutes(30), at(base, 905.0));
        assert!(!timer.is_fading());
        assert_eq!(timer.remaining(at(base, 905.0)), Some(Duration::from_secs(1800)));
        timer.cancel();
        assert!(!timer.is_active());
        assert_eq!(timer.tick(at(base, 9000.0), true), SleepAction::Idle);
    }

    #[test]
    fn mode_labels_and_indices_round_trip() {
        for (index, label) in SleepMode::LABELS.iter().enumerate() {
            let mode = SleepMode::from_index(index);
            assert_eq!(mode.index(), index);
            assert!(!label.is_empty());
        }
        assert_eq!(SleepMode::from_index(2), SleepMode::Minutes(30));
        assert_eq!(SleepMode::from_index(5), SleepMode::EndOfTrack);
        assert_eq!(SleepMode::from_index(99), SleepMode::Off);
    }

    #[test]
    fn fade_volume_reaches_zero_after_ten_seconds() {
        assert_eq!(fade_volume(80.0, 0.0), 80.0);
        assert_eq!(fade_volume(80.0, 5.0), 40.0);
        assert_eq!(fade_volume(80.0, 10.0), 0.0);
        assert_eq!(fade_volume(80.0, 20.0), 0.0);
        assert_eq!(fade_volume(80.0, f64::NAN), 80.0);
    }

    #[test]
    fn remaining_time_formats_as_minutes_and_seconds() {
        assert_eq!(format_remaining(Duration::from_secs(0)), "00:00");
        assert_eq!(format_remaining(Duration::from_secs(65)), "01:05");
        assert_eq!(format_remaining(Duration::from_secs(60 * 60)), "60:00");
        assert_eq!(format_remaining(Duration::from_millis(59_100)), "01:00");
    }
}
