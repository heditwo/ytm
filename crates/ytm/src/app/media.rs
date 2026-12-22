use ytm_core::{MediaCommand, NowPlaying, PlaybackState, RepeatMode, SearchFilter, Track};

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
            MediaCommand::Raise => self.handle.open(),
            MediaCommand::Quit => self.handle.quit(),
            MediaCommand::OpenTrack(id) => self.open_track(id),
            MediaCommand::SetShuffle(on) => self.set_shuffle(on),
            MediaCommand::SetRepeat(mode) => self.set_repeat(mode),
        }
    }

    /// Tells the system what is playing. Called when the track or its duration changes.
    pub(super) fn publish_now_playing(&self) {
        let (Some(media), Some(track)) = (self.media(), self.playback.now_playing()) else { return };
        let now = NowPlaying {
            id: &track.id,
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

    /// Tells the system whether shuffle is on and what repeat is set to.
    pub(super) fn publish_shuffle_repeat(&self) {
        let Some(media) = self.media() else { return };
        if let Err(err) = media.set_shuffle(self.playback.shuffle) {
            eprintln!("ytm: {err}");
        }
        if let Err(err) = media.set_repeat(self.playback.repeat) {
            eprintln!("ytm: {err}");
        }
    }

    fn set_shuffle(&mut self, on: bool) {
        if self.playback.shuffle != on {
            self.toggle_shuffle();
        }
    }

    fn set_repeat(&mut self, mode: RepeatMode) {
        if self.playback.repeat != mode {
            self.set_repeat_mode(mode);
        }
    }

    /// Plays a track link from the system, first from the queue or the visible list, then by
    /// asking YouTube Music for the track ID.
    fn open_track(&mut self, id: String) {
        if let Some(index) = self.playback.queue.iter().position(|track| track.id == id) {
            self.play_at(index);
            return;
        }
        if let Some(track) = self.browse.tracks.iter().find(|track| track.id == id).cloned() {
            self.play_track(track);
            return;
        }
        let Some(client) = self.client() else { return };
        let handle = self.handle.clone();
        super::spawn("ytm-open-track", move || {
            let found = client
                .catalog()
                .search_filtered(&id, SearchFilter::Songs)
                .ok()
                .and_then(|results| results.songs.into_iter().chain(results.videos).find(|track| track.id == id));
            let track = found.unwrap_or_else(|| Track {
                id: id.clone(),
                title: id.clone(),
                artists: String::new(),
                artist_links: Vec::new(),
                album: None,
                album_id: None,
                duration: None,
                cover: None,
            });
            handle.update(move |s, _| s.play_track(track));
        });
    }
}
