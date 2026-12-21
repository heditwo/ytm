use rune::{Key, KeyEvent, MediaKey, Tx};
use ytm_core::{MediaCommand, MediaControls};

use super::State;

/// Keys that reach here had no focused control to take them, so typing in search never
/// triggers them.
pub(crate) fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match &ev.key {
        Key::Escape => {
            if !s.go_back() {
                return false;
            }
        }
        Key::Left if ev.mods.alt => {
            s.go_back();
        }
        Key::Text(t) if t == " " => s.toggle_pause(),
        Key::Text(t) if t == "/" => tx.focus(crate::ui::SEARCH_KEY, true),
        Key::Text(t) if t == "n" => s.next(),
        Key::Text(t) if t == "p" => s.previous(),
        Key::Text(t) if t == "=" || t == "+" => s.adjust_volume(super::volume::VOLUME_STEP),
        Key::Text(t) if t == "-" => s.adjust_volume(-super::volume::VOLUME_STEP),
        Key::Text(t) if t == "m" => s.toggle_mute(),
        Key::Right => s.seek_forward(),
        Key::Left => s.seek_back(),
        Key::Command('q') => tx.quit(),
        Key::Media(key) if !MediaControls::OWNS_FOCUSED_KEYS => match media_command(*key) {
            Some(command) => s.run_media_command(command),
            None => return false,
        },
        _ => return false,
    }
    true
}

fn media_command(key: MediaKey) -> Option<MediaCommand> {
    Some(match key {
        MediaKey::PlayPause => MediaCommand::TogglePause,
        MediaKey::Play => MediaCommand::Play,
        MediaKey::Pause => MediaCommand::Pause,
        MediaKey::Next => MediaCommand::Next,
        MediaKey::Previous => MediaCommand::Previous,
        MediaKey::Stop => MediaCommand::Stop,
        MediaKey::FastForward => MediaCommand::SeekBy(super::playback::SEEK_STEP_SECONDS),
        MediaKey::Rewind => MediaCommand::SeekBy(-super::playback::SEEK_STEP_SECONDS),
        _ => return None,
    })
}
