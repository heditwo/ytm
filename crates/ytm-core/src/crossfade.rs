//! Crossfade curves and timing for the dual-player engine in `player.rs`.

use std::f64::consts::FRAC_PI_2;

use crate::Track;

/// How often the crossfade timer updates both players' volumes.
pub const CROSSFADE_UPDATE_HZ: f64 = 30.0;
/// Manual skips fade the old track out over this long to avoid clicks.
pub const MANUAL_FADE_SECONDS: f64 = 0.15;

/// Equal-power gains for the outgoing and incoming tracks at `progress` (0 to 1).
pub fn equal_power_gains(progress: f64) -> (f64, f64) {
    let t = if progress.is_finite() { progress.clamp(0.0, 1.0) } else { 0.0 };
    if t <= 0.0 {
        return (1.0, 0.0);
    }
    if t >= 1.0 {
        return (0.0, 1.0);
    }
    let angle = t * FRAC_PI_2;
    (angle.cos(), angle.sin())
}

/// The position at which a track of `duration` seconds starts its crossfade, or `None` when
/// crossfade is off or the duration is unknown.
pub fn crossfade_start(duration: f64, crossfade_seconds: f64) -> Option<f64> {
    if !duration.is_finite() || duration <= 0.0 || !crossfade_seconds.is_finite() || crossfade_seconds <= 0.0 {
        return None;
    }
    Some((duration - crossfade_seconds).max(0.0))
}

/// Fade-out gain for the outgoing track during a manual skip.
pub fn manual_fade_gain(progress: f64) -> f64 {
    equal_power_gains(progress).0
}

/// Update interval for the crossfade timer, in milliseconds.
pub fn update_interval_ms() -> u64 {
    (1000.0 / CROSSFADE_UPDATE_HZ).round() as u64
}

/// Whether `next` continues the same album as `current`, where crossfade is skipped in favour
/// of a gapless transition: same non-empty album name and same artist text.
pub fn same_album(current: &Track, next: &Track) -> bool {
    let Some(a) = current.album.as_deref().map(normalize) else { return false };
    let Some(b) = next.album.as_deref().map(normalize) else { return false };
    !a.is_empty() && a == b && normalize(&current.artists) == normalize(&next.artists)
}

fn normalize(text: &str) -> String {
    text.trim().to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str, artists: &str, album: Option<&str>) -> Track {
        Track {
            id: id.into(),
            title: id.into(),
            artists: artists.into(),
            artist_links: Vec::new(),
            album: album.map(str::to_owned),
            album_id: None,
            duration: Some(180),
            cover: None,
        }
    }

    #[test]
    fn equal_power_curve_keeps_constant_power() {
        assert_eq!(equal_power_gains(0.0), (1.0, 0.0));
        assert_eq!(equal_power_gains(1.0), (0.0, 1.0));
        let (out, inc) = equal_power_gains(0.5);
        assert!((out - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9);
        assert!((inc - std::f64::consts::FRAC_1_SQRT_2).abs() < 1e-9);
        for step in 0..=100 {
            let p = f64::from(step) / 100.0;
            let (o, i) = equal_power_gains(p);
            assert!((o * o + i * i - 1.0).abs() < 1e-12, "power at {p}");
        }
    }

    #[test]
    fn crossfade_starts_crossfade_seconds_before_the_end() {
        assert_eq!(crossfade_start(200.0, 5.0), Some(195.0));
        assert_eq!(crossfade_start(3.0, 5.0), Some(0.0));
        assert_eq!(crossfade_start(200.0, 0.0), None);
        assert_eq!(crossfade_start(0.0, 5.0), None);
        assert_eq!(crossfade_start(f64::NAN, 5.0), None);
    }

    #[test]
    fn ramp_runs_at_about_thirty_updates_per_second() {
        assert_eq!(update_interval_ms(), 33);
        let updates = (5.0 * CROSSFADE_UPDATE_HZ) as u32;
        assert_eq!(updates, 150);
        assert_eq!(manual_fade_gain(0.0), 1.0);
        assert_eq!(manual_fade_gain(1.0), 0.0);
        assert!(manual_fade_gain(0.5) < 0.75);
        assert!(manual_fade_gain(0.5) > 0.65);
    }

    #[test]
    fn same_album_needs_matching_album_and_artist() {
        let a = track("a", "Daft Punk", Some("Discovery"));
        assert!(same_album(&a, &track("b", "daft punk", Some(" discovery "))));
        assert!(!same_album(&a, &track("c", "Daft Punk", Some("Homework"))));
        assert!(!same_album(&a, &track("d", "Justice", Some("Discovery"))));
        assert!(!same_album(&a, &track("e", "Daft Punk", None)));
        assert!(!same_album(&track("f", "A", None), &track("g", "A", None)));
    }
}
