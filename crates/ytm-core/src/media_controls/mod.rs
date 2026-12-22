//! The operating system's media controls, so media keys, lock-screen controls and now-playing
//! widgets reach ytm while another app has focus.
//!
//! - Linux: MPRIS over D-Bus, as `org.mpris.MediaPlayer2.ytm`. Desktops bind the media keys to
//!   the active MPRIS player (Omarchy's shell, GNOME, KDE, `playerctl`).
//! - Windows: the System Media Transport Controls, which receive the media keys and show the
//!   media flyout.
//!
//! [`MediaControls::OWNS_FOCUSED_KEYS`] tells the app whether media keys pressed in its own
//! window reach these controls too, in which case handling them in the window would act twice.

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

/// What the user asked for through a media key or a system media widget.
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
    /// Show the window and bring it to the front.
    Raise,
    /// Exit the app.
    Quit,
    /// Play the track with this YouTube video ID.
    OpenTrack(String),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
}

/// The track to show in system media widgets.
#[derive(Debug, Clone, Copy)]
pub struct NowPlaying<'a> {
    /// The YouTube video ID.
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

/// Registration with the system media controls. Dropping it unregisters.
pub struct MediaControls {
    inner: Mutex<platform::Controls>,
}

impl std::fmt::Debug for MediaControls {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaControls").finish_non_exhaustive()
    }
}

impl MediaControls {
    /// On Windows, a media key pressed in ytm's focused window still goes to these controls. On
    /// Linux, the desktop grabs media keys it routes to MPRIS, so a key that reaches the window
    /// went nowhere else.
    pub const OWNS_FOCUSED_KEYS: bool = cfg!(windows);

    /// Registers ytm. `on_command` runs on a system thread, not the UI thread.
    pub fn new(on_command: impl Fn(MediaCommand) + Send + Sync + 'static) -> Result<Self> {
        Ok(Self { inner: Mutex::new(platform::Controls::new(Arc::new(on_command))?) })
    }

    pub fn set_now_playing(&self, now: &NowPlaying<'_>) -> Result<()> {
        self.inner.lock().unwrap().set_now_playing(now)
    }

    /// Media widgets move the position on their own while playing, so call this when playback
    /// starts, pauses, stops or seeks, not on every position update.
    pub fn set_playback(&self, state: PlaybackState) -> Result<()> {
        self.inner.lock().unwrap().set_playback(state)
    }

    /// Publishes the volume to MPRIS. Windows SMTC has no volume API, so it is a no-op there.
    pub fn set_volume(&self, volume: f64) -> Result<()> {
        self.inner.lock().unwrap().set_volume(volume)
    }

    /// Publishes whether shuffle is on.
    pub fn set_shuffle(&self, shuffle: bool) -> Result<()> {
        self.inner.lock().unwrap().set_shuffle(shuffle)
    }

    /// Publishes the repeat mode.
    pub fn set_repeat(&self, repeat: RepeatMode) -> Result<()> {
        self.inner.lock().unwrap().set_repeat(repeat)
    }
}
