//! The Lyrics tab: loads the current track's lyrics, highlights the sung line from the playback
//! position without view reruns, and scrolls it into view.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::Duration;

use rune::{AppHandle, Live, Tx};
use ytm_core::Lyrics;

use super::{State, spawn};

const ACTIVE_OPACITY: f32 = 1.0;
const INACTIVE_OPACITY: f32 = 0.42;
const TICK: Duration = Duration::from_millis(100);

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
    ticking: Arc<AtomicBool>,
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
        self.ticking.store(false, Ordering::Relaxed);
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
    /// Starts the lightweight ticker that moves the lyric highlight while a track plays.
    pub(crate) fn start_lyrics_ticker(&self) {
        let handle: AppHandle<State> = self.handle.clone();
        let ticking = Arc::clone(&self.lyrics.ticking);
        let _ = thread::Builder::new().name("ytm-lyrics-tick".into()).spawn(move || {
            loop {
                thread::sleep(TICK);
                if !ticking.load(Ordering::Relaxed) {
                    continue;
                }
                handle.update(|s, tx| s.lyrics_tick(tx));
            }
        });
    }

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
    /// Returns whether the view must redraw.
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
        let position_ms = self.position_ms();
        if self.lyrics.lyrics.as_ref().is_some_and(|lyrics| lyrics.synced) {
            let active = self.lyrics.current_line(position_ms);
            if self.lyrics.set_active(active) {
                changed = true;
            }
        }
        let tick = self.lyrics.showing_synced() && !self.playback.paused && !self.lyrics.frozen;
        self.lyrics.ticking.store(tick, Ordering::Relaxed);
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

    /// Reads the current playback position and updates the highlighted line. Runs on the
    /// lyrics ticker without a view rerun.
    pub(crate) fn lyrics_tick(&mut self, tx: &mut Tx) {
        if self.lyrics.showing_synced() {
            let position_ms = self.position_ms();
            let active = self.lyrics.current_line(position_ms);
            if self.lyrics.set_active(active)
                && let Some(index) = active
            {
                tx.scroll_center_in("lyrics-scroll", format!("lyric/{index}"));
            }
        }
        tx.live_only();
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
