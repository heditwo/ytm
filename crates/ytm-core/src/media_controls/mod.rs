//! OS media controls (Linux MPRIS, Windows SMTC) for media keys and now-playing widgets.
//! [`MediaControls::OWNS_FOCUSED_KEYS`] tells the app whether keys pressed in its own window
//! already reach these controls and must not be handled twice.

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod platform;
#[cfg(windows)]
#[path = "windows.rs"]
mod platform;
#[cfg(not(any(target_os = "linux", windows)))]
#[path = "unsupported.rs"]
mod platform;

use std::sync::{Arc, Mutex};

use crate::Result;
use crate::settings::RepeatMode;

/// Command from a media key or system widget.
#[derive(Debug, Clone, PartialEq)]
pub enum MediaCommand {
    Play,
    Pause,
    TogglePause,
    Next,
    Previous,
    Stop,
    /// Seconds, negative to go back.
    SeekBy(f64),
    /// Seconds from the start of the track.
    SeekTo(f64),
    /// System volume, 0.0 to 1.0.
    SetVolume(f64),
    /// Show and focus the window.
    Raise,
    Quit,
    /// Play this YouTube video ID.
    OpenTrack(String),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
}

/// Track shown in system media widgets.
#[derive(Debug, Clone, Copy)]
pub struct NowPlaying<'a> {
    pub id: &'a str,
    pub title: &'a str,
    pub artists: &'a str,
    pub album: Option<&'a str>,
    pub cover_url: Option<&'a str>,
    /// Seconds, once known.
    pub duration: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlaybackState {
    Stopped,
    /// Position in seconds.
    Playing(f64),
    /// Position in seconds.
    Paused(f64),
}

type CommandHandler = Arc<dyn Fn(MediaCommand) + Send + Sync>;

/// Media controls registration; dropping unregisters.
pub struct MediaControls {
    inner: Mutex<platform::Controls>,
}

impl std::fmt::Debug for MediaControls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaControls").finish_non_exhaustive()
    }
}

impl MediaControls {
    /// Windows delivers keys in ytm's focused window to these controls; Linux desktops grab keys
    /// routed to MPRIS, so a key reaching the window went nowhere else.
    pub const OWNS_FOCUSED_KEYS: bool = cfg!(windows);

    /// Registers ytm; `on_command` runs on a system thread, not the UI.
    pub fn new(on_command: impl Fn(MediaCommand) + Send + Sync + 'static) -> Result<Self> {
        Ok(Self { inner: Mutex::new(platform::Controls::new(Arc::new(on_command))?) })
    }

    pub fn set_now_playing(&self, now: &NowPlaying<'_>) -> Result<()> {
        self.inner.lock().unwrap().set_now_playing(now)
    }

    /// Call on play, pause, stop or seek, not on every position update.
    pub fn set_playback(&self, state: PlaybackState) -> Result<()> {
        self.inner.lock().unwrap().set_playback(state)
    }

    /// Publishes volume to MPRIS; no-op on Windows (no SMTC volume API).
    pub fn set_volume(&self, volume: f64) -> Result<()> {
        self.inner.lock().unwrap().set_volume(volume)
    }

    /// Publishes shuffle state.
    pub fn set_shuffle(&self, shuffle: bool) -> Result<()> {
        self.inner.lock().unwrap().set_shuffle(shuffle)
    }

    /// Publishes repeat mode.
    pub fn set_repeat(&self, repeat: RepeatMode) -> Result<()> {
        self.inner.lock().unwrap().set_repeat(repeat)
    }
}
