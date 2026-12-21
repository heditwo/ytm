use ytm_core::{MediaCommand, NowPlaying, PlaybackState};

use super::State;

impl State {
    /// Media keys and system media widgets act on the app through this.
    pub(super) fn media_commands(&self) -> impl Fn(MediaCommand) + Send + Sync + 'static {
        let handle = self.handle.clone();
        move |command| handle.update(move |s, _| s.run_media_command(command))
    }

    pub(super) fn run_media_command(&mut self, command: MediaCommand) {
        match command {
            MediaCommand::Play if self.playback.paused => self.toggle_pause(),
            MediaCommand::Pause if !self.playback.paused => self.toggle_pause(),
            MediaCommand::Play | MediaCommand::Pause => {}
            MediaCommand::TogglePause => self.toggle_pause(),
            MediaCommand::Next => self.next(),
            MediaCommand::Previous => self.previous(),
            MediaCommand::Stop => self.stop(),
            MediaCommand::SeekBy(seconds) => self.seek_by(seconds),
            MediaCommand::SeekTo(seconds) => self.seek_to(seconds),
            MediaCommand::SetVolume(volume) => self.set_media_volume(volume),
        }
    }

    /// Tells the system what is playing. Called when the track or its duration changes.
    pub(super) fn publish_now_playing(&self) {
        let (Some(media), Some(track)) = (self.media(), self.playback.now_playing()) else { return };
        let now = NowPlaying {
            title: &track.title,
            artists: &track.artists,
            album: track.album.as_deref(),
            cover_url: track.cover.as_deref(),
            duration: (self.playback.duration > 0.0).then_some(self.playback.duration),
        };
        if let Err(err) = media.set_now_playing(&now) {
            eprintln!("ytm: {err}");
        }
    }

    /// Tells the system whether ytm is playing, and where. Called on play, pause, stop and seek.
    pub(super) fn publish_playback(&self) {
        let Some(media) = self.media() else { return };
        let position = self.playback.position();
        let state = match (self.playback.now_playing(), self.playback.paused) {
            (None, _) => PlaybackState::Stopped,
            (Some(_), true) => PlaybackState::Paused(position),
            (Some(_), false) => PlaybackState::Playing(position),
        };
        if let Err(err) = media.set_playback(state) {
            eprintln!("ytm: {err}");
        }
    }
}
