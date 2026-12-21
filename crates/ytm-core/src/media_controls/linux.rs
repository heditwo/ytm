use std::time::Duration;

use souvlaki::{
    MediaControlEvent, MediaControls as Mpris, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig,
    SeekDirection,
};

use super::{CommandHandler, MediaCommand, NowPlaying, PlaybackState};
use crate::{Error, Result};

/// Seconds that a plain MPRIS seek moves.
const SEEK_STEP: f64 = 10.0;

pub(super) struct Controls {
    mpris: Mpris,
}

impl Controls {
    pub(super) fn new(on_command: CommandHandler) -> Result<Self> {
        let config = PlatformConfig { dbus_name: "ytm", display_name: "YouTube Music", hwnd: None };
        let mut mpris = Mpris::new(config).map_err(mpris_error)?;
        mpris
            .attach(move |event| {
                if let Some(command) = command(event) {
                    on_command(command);
                }
            })
            .map_err(mpris_error)?;
        Ok(Self { mpris })
    }

    pub(super) fn set_now_playing(&mut self, now: &NowPlaying<'_>) -> Result<()> {
        let metadata = MediaMetadata {
            title: Some(now.title),
            artist: Some(now.artists),
            album: now.album,
            cover_url: now.cover_url,
            duration: now.duration.map(Duration::from_secs_f64),
        };
        self.mpris.set_metadata(metadata).map_err(mpris_error)
    }

    pub(super) fn set_playback(&mut self, state: PlaybackState) -> Result<()> {
        let position = |seconds: f64| Some(MediaPosition(Duration::from_secs_f64(seconds.max(0.0))));
        let playback = match state {
            PlaybackState::Stopped => MediaPlayback::Stopped,
            PlaybackState::Playing(at) => MediaPlayback::Playing { progress: position(at) },
            PlaybackState::Paused(at) => MediaPlayback::Paused { progress: position(at) },
        };
        self.mpris.set_playback(playback).map_err(mpris_error)
    }

    pub(super) fn set_volume(&mut self, volume: f64) -> Result<()> {
        self.mpris.set_volume(volume.clamp(0.0, 1.0)).map_err(mpris_error)
    }
}

fn command(event: MediaControlEvent) -> Option<MediaCommand> {
    let signed = |direction, seconds: f64| match direction {
        SeekDirection::Forward => seconds,
        SeekDirection::Backward => -seconds,
    };
    Some(match event {
        MediaControlEvent::Play => MediaCommand::Play,
        MediaControlEvent::Pause => MediaCommand::Pause,
        MediaControlEvent::Toggle => MediaCommand::TogglePause,
        MediaControlEvent::Next => MediaCommand::Next,
        MediaControlEvent::Previous => MediaCommand::Previous,
        MediaControlEvent::Stop => MediaCommand::Stop,
        MediaControlEvent::Seek(direction) => MediaCommand::SeekBy(signed(direction, SEEK_STEP)),
        MediaControlEvent::SeekBy(direction, by) => MediaCommand::SeekBy(signed(direction, by.as_secs_f64())),
        MediaControlEvent::SetPosition(MediaPosition(at)) => MediaCommand::SeekTo(at.as_secs_f64()),
        MediaControlEvent::SetVolume(volume) => MediaCommand::SetVolume(volume),
        _ => return None,
    })
}

fn mpris_error(err: souvlaki::Error) -> Error {
    Error::MediaControls(format!("MPRIS: {err:?}"))
}
