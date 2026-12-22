use ytm_core::{Settings, clamp_volume};

use super::State;

pub(crate) const VOLUME_STEP: f32 = 5.0;
const WHEEL_NOTCH_POINTS: f32 = 40.0;

impl State {
    /// Loads saved volume and mute and applies them once mpv and media controls exist.
    pub(super) fn apply_volume_settings(&mut self) {
        let settings = Settings::load();
        self.playback.volume = clamp_volume(settings.volume);
        self.playback.muted = settings.muted;
        self.apply_playback_settings(&settings);
        self.apply_volume();
        self.publish_volume();
    }

    pub(crate) fn slider_volume(&mut self, percent: f32, done: bool) {
        self.set_volume(percent);
        if done {
            self.save_settings();
        }
    }

    pub(super) fn adjust_volume(&mut self, delta: f32) {
        self.set_volume(self.playback.volume + delta);
        self.save_settings();
    }

    pub(super) fn set_media_volume(&mut self, fraction: f64) {
        let percent = if fraction.is_finite() { (fraction * 100.0) as f32 } else { 0.0 };
        self.playback.muted = false;
        self.set_volume(percent);
        self.save_settings();
    }

    pub(crate) fn toggle_mute(&mut self) {
        if self.playback.is_muted() {
            self.playback.muted = false;
            if self.playback.volume <= 0.0 {
                self.playback.volume = 50.0;
            }
        } else {
            self.playback.muted = true;
        }
        self.apply_volume();
        self.publish_volume();
        self.save_settings();
    }

    /// Returns whether the wheel event was consumed.
    pub(crate) fn scroll_volume(&mut self, dy: f32, ticks: Option<f32>) -> bool {
        let Some(notches) = wheel_notches(dy, ticks, &mut self.playback.wheel_remainder) else { return false };
        if notches != 0.0 {
            self.adjust_volume(notches * VOLUME_STEP);
        }
        true
    }

    fn set_volume(&mut self, percent: f32) {
        let volume = clamp_volume(percent);
        self.playback.volume = volume;
        if volume > 0.0 {
            self.playback.muted = false;
        }
        self.apply_volume();
        self.publish_volume();
    }

    fn apply_volume(&self) {
        let Some(player) = self.player() else { return };
        if let Err(err) = player.set_volume(f64::from(self.playback.volume)) {
            eprintln!("ytm: could not set volume: {err}");
        }
        if let Err(err) = player.set_muted(self.playback.muted) {
            eprintln!("ytm: could not set mute: {err}");
        }
    }

    fn publish_volume(&self) {
        let Some(media) = self.media() else { return };
        let volume = if self.playback.is_muted() { 0.0 } else { f64::from(self.playback.volume) / 100.0 };
        if let Err(err) = media.set_volume(volume) {
            eprintln!("ytm: {err}");
        }
    }

    fn save_settings(&self) {
        let mut settings = Settings::load();
        settings.volume = self.playback.volume;
        settings.muted = self.playback.muted;
        if let Err(err) = settings.save() {
            eprintln!("ytm: could not save settings: {err}");
        }
    }
}

/// A wheel up (negative dy or positive ticks) raises the volume. Precise trackpad deltas
/// accumulate until they reach one notch.
fn wheel_notches(dy: f32, ticks: Option<f32>, remainder: &mut f32) -> Option<f32> {
    match ticks {
        Some(ticks) if ticks.is_finite() => Some(-ticks),
        Some(_) => None,
        None if !dy.is_finite() => None,
        None => {
            *remainder += -dy / WHEEL_NOTCH_POINTS;
            let whole = remainder.trunc();
            *remainder -= whole;
            Some(whole)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamps_slider_values() {
        assert_eq!(clamp_volume(-10.0), 0.0);
        assert_eq!(clamp_volume(42.5), 42.5);
        assert_eq!(clamp_volume(200.0), 100.0);
        assert_eq!(clamp_volume(f32::NAN), 0.0);
        assert_eq!(clamp_volume(f32::INFINITY), 0.0);
    }

    #[test]
    fn wheel_moves_five_percent_per_notch_and_accumulates_precise_deltas() {
        let mut remainder = 0.0;
        assert_eq!(wheel_notches(0.0, Some(-1.0), &mut remainder), Some(1.0));
        assert_eq!(wheel_notches(-40.0, None, &mut remainder), Some(1.0));
        assert_eq!(wheel_notches(-20.0, None, &mut remainder), Some(0.0));
        assert_eq!(wheel_notches(-20.0, None, &mut remainder), Some(1.0));
        assert_eq!(wheel_notches(40.0, None, &mut remainder), Some(-1.0));
        assert_eq!(wheel_notches(f32::NAN, None, &mut remainder), None);
    }
}
