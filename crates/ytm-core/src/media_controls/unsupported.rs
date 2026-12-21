use super::{CommandHandler, NowPlaying, PlaybackState};
use crate::Result;

/// No system media controls on this platform yet: media keys work only while ytm has focus.
pub(super) struct Controls;

impl Controls {
    pub(super) fn new(_: CommandHandler) -> Result<Self> {
        Ok(Self)
    }

    pub(super) fn set_now_playing(&mut self, _: &NowPlaying<'_>) -> Result<()> {
        Ok(())
    }

    pub(super) fn set_playback(&mut self, _: PlaybackState) -> Result<()> {
        Ok(())
    }

    pub(super) fn set_volume(&mut self, _: f64) -> Result<()> {
        Ok(())
    }
}
