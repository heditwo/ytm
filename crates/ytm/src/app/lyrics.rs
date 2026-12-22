//! The Lyrics tab: loads the current track's lyrics, highlights the sung line from the playback
//! position without view reruns, and scrolls it into view.

use std::time::Duration;

use rune::{Live, Tx, WakeKey};
use ytm_core::Lyrics;

use super::{State, spawn};

const ACTIVE_OPACITY: f32 = 1.0;
const INACTIVE_OPACITY: f32 = 0.42;
const LYRICS_WAKE: WakeKey = WakeKey::new(0x6C797269);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum RightTab {
    #[default]
    UpNext,
    Lyrics,
}

#[derive(Default)]
pub(crate) struct LyricsUi {
    pub(crate) tab: RightTab,
    /// The track the lyrics belong to.
    track_id: Option<String>,
    pub(crate) lyrics: Option<Lyrics>,
    pub(crate) loading: bool,
    pub(crate) error: Option<String>,
    /// Per-line opacity for synced lyrics, written from the playback position.
    pub(crate) colors: Vec<Live<f32>>,
    active: Option<usize>,
    generation: u64,
    /// Snapshot scenes stay still so the highlighted line does not move during a settle.
    frozen: bool,
}

impl LyricsUi {
    fn reset(&mut self, track_id: Option<String>) {
        self.track_id = track_id;
        self.lyrics = None;
        self.loading = false;
        self.error = None;
        self.colors.clear();
        self.active = None;
        self.generation = self.generation.wrapping_add(1);
    }

    fn install(&mut self, lyrics: Option<Lyrics>, position_ms: u32) {
        self.loading = false;
        self.error = None;
        match lyrics {
            Some(lyrics) => {
                self.colors = if lyrics.synced {
                    (0..lyrics.lines.len()).map(|_| Live::new(INACTIVE_OPACITY)).collect()
                } else {
                    Vec::new()
                };
                self.lyrics = Some(lyrics);
                let active = self.current_line(position_ms);
                self.set_active(active);
            }
            None => {
                self.lyrics = None;
                self.colors.clear();
                self.active = None;
            }
        }
    }

    fn current_line(&self, position_ms: u32) -> Option<usize> {
        let lyrics = self.lyrics.as_ref()?;
        lyrics.current_line(position_ms)
    }

    /// Updates the live line opacities. Returns true when the active line changed.
    fn set_active(&mut self, active: Option<usize>) -> bool {
        if self.active == active {
            return false;
        }
        self.active = active;
        for (index, color) in self.colors.iter().enumerate() {
            let opacity = if Some(index) == active { ACTIVE_OPACITY } else { INACTIVE_OPACITY };
            color.set(opacity);
        }
        true
    }

    fn showing_synced(&self) -> bool {
        self.tab == RightTab::Lyrics && self.lyrics.as_ref().is_some_and(|lyrics| lyrics.synced)
    }
}

impl State {
    pub(crate) fn select_right_tab(&mut self, tab: RightTab) {
        if self.lyrics.tab == tab {
            return;
        }
        self.lyrics.tab = tab;
        self.sync_lyrics();
    }

    fn position_ms(&self) -> u32 {
        (self.playback.position().max(0.0) * 1000.0).min(f64::from(u32::MAX)) as u32
    }

    /// Keeps the lyrics in step with the current track and starts a load when needed.
    /// Returns whether the view must redraw; live line changes only publish Live opacities.
    pub(crate) fn sync_lyrics(&mut self) -> bool {
        if self.lyrics.frozen {
            return false;
        }
        let current_track = self.playback.now_playing().map(|track| track.id.clone());
        let mut changed = false;
        if self.lyrics.track_id != current_track {
            self.lyrics.reset(current_track.clone());
            changed = true;
        }
        if self.lyrics.tab == RightTab::Lyrics
            && let Some(track_id) = current_track
            && self.lyrics.lyrics.is_none()
            && !self.lyrics.loading
            && self.lyrics.error.is_none()
        {
            self.lyrics.loading = true;
            let generation = self.lyrics.generation;
            let handle = self.handle.clone();
            if let Some(client) = self.client() {
                changed = true;
                spawn("ytm-lyrics", move || {
                    let result = client.lyrics().get(&track_id).map_err(|err| err.to_string());
                    handle.update(move |s, _| s.finish_lyrics_load(generation, result));
                });
            } else {
                self.lyrics.loading = false;
            }
        }
        self.update_active_line();
        changed
    }

    fn update_active_line(&mut self) -> bool {
        let position_ms = self.position_ms();
        if self.lyrics.lyrics.as_ref().is_some_and(|lyrics| lyrics.synced) {
            let active = self.lyrics.current_line(position_ms);
            return self.lyrics.set_active(active);
        }
        false
    }

    fn lyrics_playing(&self) -> bool {
        self.lyrics.showing_synced()
            && !self.playback.paused
            && !self.playback.pending
            && !self.lyrics.frozen
            && self.playback.now_playing().is_some()
    }

    fn schedule_lyrics(&self, tx: &mut Tx) {
        let delay = if self.lyrics_playing() {
            self.lyrics.lyrics.as_ref().and_then(|lyrics| next_line_delay(lyrics, self.position_ms()))
        } else {
            None
        };
        match delay {
            Some(delay) => tx.wake_after_key(LYRICS_WAKE, delay),
            None => tx.cancel_wake(LYRICS_WAKE),
        }
    }

    /// Runs from `poll`: updates the highlighted line and schedules the next line boundary.
    /// Returns whether the view must redraw; Live opacity changes draw without a view commit.
    pub(crate) fn poll_lyrics(&mut self, tx: &mut Tx) -> bool {
        let previous_active = self.lyrics.active;
        let changed = self.sync_lyrics();
        if self.lyrics.active != previous_active
            && let Some(index) = self.lyrics.active
        {
            tx.scroll_center_in("lyrics-scroll", format!("lyric/{index}"));
        }
        self.schedule_lyrics(tx);
        changed
    }

    fn finish_lyrics_load(&mut self, generation: u64, result: Result<Option<Lyrics>, String>) {
        if self.lyrics.generation != generation || self.lyrics.track_id.is_none() {
            return;
        }
        match result {
            Ok(lyrics) => self.lyrics.install(lyrics, self.position_ms()),
            Err(err) => {
                self.lyrics.loading = false;
                self.lyrics.error = Some(err);
            }
        }
    }

    /// Snapshot scene: shows `lyrics` for `track_id` with the highlighted line at `position_ms`.
    pub(crate) fn set_scene_lyrics(&mut self, track_id: &str, lyrics: Option<Lyrics>, position_ms: u32) {
        self.lyrics.frozen = true;
        self.lyrics.reset(Some(track_id.to_owned()));
        self.lyrics.frozen = true;
        self.lyrics.tab = RightTab::Lyrics;
        self.lyrics.install(lyrics, position_ms);
    }
}

fn next_line_delay(lyrics: &Lyrics, position_ms: u32) -> Option<Duration> {
    if !lyrics.synced {
        return None;
    }
    let next = lyrics.lines.partition_point(|line| line.start_ms <= position_ms);
    let line = lyrics.lines.get(next)?;
    Some(Duration::from_millis(u64::from(line.start_ms.saturating_sub(position_ms))))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ytm_core::LyricLine;

    fn synced() -> Lyrics {
        let line = |ms, text: &str| LyricLine { start_ms: ms, text: text.into() };
        Lyrics {
            lines: vec![line(0, "one"), line(1000, "two"), line(2500, "three")],
            synced: true,
            source: String::new(),
        }
    }

    #[test]
    fn wakes_only_at_the_next_synced_line_boundary() {
        let lyrics = synced();
        assert_eq!(next_line_delay(&lyrics, 0), Some(Duration::from_millis(1000)));
        assert_eq!(next_line_delay(&lyrics, 999), Some(Duration::from_millis(1)));
        assert_eq!(next_line_delay(&lyrics, 1000), Some(Duration::from_millis(1500)));
        assert_eq!(next_line_delay(&lyrics, 2499), Some(Duration::from_millis(1)));
        assert_eq!(next_line_delay(&lyrics, 2500), None, "last line needs no wake");
        assert_eq!(next_line_delay(&lyrics, 60_000), None);

        let mut plain = lyrics;
        plain.synced = false;
        assert_eq!(next_line_delay(&plain, 0), None, "plain lyrics never wake");
    }
}
