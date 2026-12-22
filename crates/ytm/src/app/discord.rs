use ytm_core::DiscordNowPlaying;

use super::State;

impl State {
    /// Publishes what is playing to Discord, or clears the presence when it is off.
    pub(super) fn publish_discord(&self) {
        let Some(discord) = self.discord() else { return };
        if !self.playback.discord_presence {
            discord.clear();
            return;
        }
        let Some(track) = self.playback.now_playing() else {
            discord.clear();
            return;
        };
        let duration = if self.playback.duration > 0.0 {
            self.playback.duration
        } else {
            track.duration.map(f64::from).unwrap_or(0.0)
        };
        let now = DiscordNowPlaying {
            track: track.clone(),
            position: self.playback.position(),
            duration,
            paused: self.playback.paused || self.playback.pending,
        };
        discord.set_now_playing(Some(&now));
    }

    pub(crate) fn toggle_discord_presence(&mut self) {
        self.playback.discord_presence = !self.playback.discord_presence;
        self.save_playback_settings();
        self.publish_discord();
    }
}
