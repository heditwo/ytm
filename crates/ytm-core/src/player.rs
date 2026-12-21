use std::sync::Arc;

use libmpv2::events::{Event, PropertyData};
use libmpv2::{Format, Mpv, mpv_end_file_reason};

use crate::{Result, Stream};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlayerEvent {
    /// Seconds into the track, about 15 times a second while playing.
    Position(f64),
    /// Seconds, once the stream is open.
    Duration(f64),
    Paused(bool),
    /// The track played to its end.
    Ended,
    /// mpv could not open or decode the stream.
    Failed,
}

/// Audio playback through libmpv. mpv handles HTTP range requests, demuxing, caching and seeking
/// on its own threads, so every method returns at once and progress arrives as [`PlayerEvent`]s.
#[derive(Clone)]
pub struct Player {
    mpv: Arc<Mpv>,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player").finish_non_exhaustive()
    }
}

const POSITION: u64 = 1;
const DURATION: u64 = 2;
const PAUSE: u64 = 3;

impl Player {
    /// Starts mpv. `on_event` runs on mpv's event thread.
    pub fn new(mut on_event: impl FnMut(PlayerEvent) + Send + 'static) -> Result<Self> {
        let mpv = Mpv::with_initializer(|init| {
            init.set_option("video", "no")?;
            init.set_option("ytdl", "no")?;
            init.set_option("audio-display", "no")?;
            init.set_option("cache", "yes")?;
            init.set_option("demuxer-max-bytes", "64MiB")?;
            init.set_option("gapless-audio", "weak")?;
            init.set_option("audio-client-name", "ytm")?;
            Ok(())
        })?;
        mpv.disable_deprecated_events()?;
        mpv.observe_property("time-pos", Format::Double, POSITION)?;
        mpv.observe_property("duration", Format::Double, DURATION)?;
        mpv.observe_property("pause", Format::Flag, PAUSE)?;

        let mpv = Arc::new(mpv);
        let events = Arc::clone(&mpv);
        std::thread::Builder::new().name("mpv-events".into()).spawn(move || {
            loop {
                let Some(event) = events.wait_event(-1.0) else { continue };
                let event = match event {
                    Ok(Event::Shutdown) => return,
                    Ok(Event::PropertyChange { reply_userdata, change, .. }) => match (reply_userdata, change) {
                        (POSITION, PropertyData::Double(t)) => PlayerEvent::Position(t),
                        (DURATION, PropertyData::Double(d)) => PlayerEvent::Duration(d),
                        (PAUSE, PropertyData::Flag(p)) => PlayerEvent::Paused(p),
                        _ => continue,
                    },
                    Ok(Event::EndFile(mpv_end_file_reason::Eof)) => PlayerEvent::Ended,
                    Ok(Event::EndFile(mpv_end_file_reason::Error)) => PlayerEvent::Failed,
                    _ => continue,
                };
                on_event(event);
            }
        })?;
        Ok(Self { mpv })
    }

    /// Replaces the current track and plays.
    pub fn load(&self, stream: &Stream) -> Result<()> {
        self.mpv.set_property("user-agent", stream.user_agent.as_deref().unwrap_or_default())?;
        self.mpv.set_property("volume-gain", stream.gain_db)?;
        self.mpv.command("loadfile", &[&stream.url, "replace"])?;
        self.mpv.set_property("pause", false)?;
        Ok(())
    }

    pub fn toggle_pause(&self) -> Result<()> {
        self.mpv.command("cycle", &["pause"])?;
        Ok(())
    }

    pub fn seek(&self, seconds: f64) -> Result<()> {
        self.mpv.command("seek", &[&seconds.to_string(), "absolute"])?;
        Ok(())
    }

    pub fn seek_relative(&self, seconds: f64) -> Result<()> {
        self.mpv.command("seek", &[&seconds.to_string(), "relative"])?;
        Ok(())
    }

    pub fn set_volume(&self, percent: f64) -> Result<()> {
        self.mpv.set_property("volume", mpv_volume(percent))?;
        Ok(())
    }

    pub fn set_muted(&self, muted: bool) -> Result<()> {
        self.mpv.set_property("mute", muted)?;
        Ok(())
    }

    pub fn stop(&self) -> Result<()> {
        self.mpv.command("stop", &[])?;
        Ok(())
    }
}

/// mpv's soft-volume property already applies a cubic gain curve, so the slider maps linearly to it.
fn mpv_volume(percent: f64) -> f64 {
    if percent.is_finite() { percent.clamp(0.0, 100.0) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_maps_linearly_to_mpv_volume_and_clamps() {
        assert_eq!(mpv_volume(0.0), 0.0);
        assert_eq!(mpv_volume(35.0), 35.0);
        assert_eq!(mpv_volume(100.0), 100.0);
        assert_eq!(mpv_volume(-10.0), 0.0);
        assert_eq!(mpv_volume(150.0), 100.0);
        assert_eq!(mpv_volume(f64::NAN), 0.0);
    }
}
