//! System Media Transport Controls without a window handle.
//!
//! The usual route, `ISystemMediaTransportControlsInterop::GetForWindow`, needs the app's
//! `HWND`, which Rune does not expose. A `MediaPlayer` owns controls of its own; with its
//! automatic command handling off, ytm drives them like any app would.

use windows::Foundation::{TimeSpan, TypedEventHandler, Uri};
use windows::Media::Playback::MediaPlayer;
use windows::Media::{
    MediaPlaybackStatus, MediaPlaybackType, PlaybackPositionChangeRequestedEventArgs, SystemMediaTransportControls,
    SystemMediaTransportControlsButton, SystemMediaTransportControlsButtonPressedEventArgs,
    SystemMediaTransportControlsTimelineProperties,
};
use windows::Storage::Streams::RandomAccessStreamReference;
use windows::core::HSTRING;

use super::{CommandHandler, MediaCommand, NowPlaying, PlaybackState};
use crate::Result;

/// `TimeSpan` counts 100-nanosecond ticks.
const TICKS_PER_SECOND: f64 = 10_000_000.0;

pub(super) struct Controls {
    // Owns `smtc`; dropping it unregisters.
    _player: MediaPlayer,
    smtc: SystemMediaTransportControls,
    duration: Option<f64>,
}

impl Controls {
    pub(super) fn new(on_command: CommandHandler) -> Result<Self> {
        let player = MediaPlayer::new()?;
        player.CommandManager()?.SetIsEnabled(false)?;
        let smtc = player.SystemMediaTransportControls()?;
        smtc.SetIsEnabled(true)?;
        smtc.SetIsPlayEnabled(true)?;
        smtc.SetIsPauseEnabled(true)?;
        smtc.SetIsNextEnabled(true)?;
        smtc.SetIsPreviousEnabled(true)?;
        smtc.SetIsStopEnabled(true)?;

        let on_button = on_command.clone();
        smtc.ButtonPressed(&TypedEventHandler::<
            SystemMediaTransportControls,
            SystemMediaTransportControlsButtonPressedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref()
                && let Some(command) = button_command(args.Button()?)
            {
                on_button(command);
            }
            Ok(())
        }))?;
        smtc.PlaybackPositionChangeRequested(&TypedEventHandler::<
            SystemMediaTransportControls,
            PlaybackPositionChangeRequestedEventArgs,
        >::new(move |_, args| {
            if let Some(args) = args.as_ref() {
                on_command(MediaCommand::SeekTo(seconds(args.RequestedPlaybackPosition()?)));
            }
            Ok(())
        }))?;
        Ok(Self { _player: player, smtc, duration: None })
    }

    pub(super) fn set_now_playing(&mut self, now: &NowPlaying<'_>) -> Result<()> {
        let updater = self.smtc.DisplayUpdater()?;
        updater.SetType(MediaPlaybackType::Music)?;
        let music = updater.MusicProperties()?;
        music.SetTitle(&HSTRING::from(now.title))?;
        music.SetArtist(&HSTRING::from(now.artists))?;
        music.SetAlbumTitle(&HSTRING::from(now.album.unwrap_or_default()))?;
        match now.cover_url {
            Some(url) => updater
                .SetThumbnail(&RandomAccessStreamReference::CreateFromUri(&Uri::CreateUri(&HSTRING::from(url))?)?)?,
            None => updater.SetThumbnail(None)?,
        }
        updater.Update()?;
        self.duration = now.duration;
        Ok(())
    }

    pub(super) fn set_playback(&mut self, state: PlaybackState) -> Result<()> {
        let (status, position) = match state {
            PlaybackState::Stopped => (MediaPlaybackStatus::Stopped, 0.0),
            PlaybackState::Playing(at) => (MediaPlaybackStatus::Playing, at),
            PlaybackState::Paused(at) => (MediaPlaybackStatus::Paused, at),
        };
        self.smtc.SetPlaybackStatus(status)?;
        if let Some(duration) = self.duration {
            let timeline = SystemMediaTransportControlsTimelineProperties::new()?;
            timeline.SetStartTime(time_span(0.0))?;
            timeline.SetMinSeekTime(time_span(0.0))?;
            timeline.SetEndTime(time_span(duration))?;
            timeline.SetMaxSeekTime(time_span(duration))?;
            timeline.SetPosition(time_span(position))?;
            self.smtc.UpdateTimelineProperties(&timeline)?;
        }
        Ok(())
    }

    pub(super) fn set_volume(&mut self, _volume: f64) -> Result<()> {
        Ok(())
    }
}

fn button_command(button: SystemMediaTransportControlsButton) -> Option<MediaCommand> {
    Some(match button {
        SystemMediaTransportControlsButton::Play => MediaCommand::Play,
        SystemMediaTransportControlsButton::Pause => MediaCommand::Pause,
        SystemMediaTransportControlsButton::Next => MediaCommand::Next,
        SystemMediaTransportControlsButton::Previous => MediaCommand::Previous,
        SystemMediaTransportControlsButton::Stop => MediaCommand::Stop,
        _ => return None,
    })
}

fn time_span(seconds: f64) -> TimeSpan {
    TimeSpan { duration: (seconds.max(0.0) * TICKS_PER_SECOND) as i64 }
}

fn seconds(span: TimeSpan) -> f64 {
    span.duration as f64 / TICKS_PER_SECOND
}
