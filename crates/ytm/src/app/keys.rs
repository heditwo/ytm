use rune::{Key, KeyEvent, Tx};

use super::State;

/// Keys that reach here had no focused control to take them, so typing in search never
/// triggers them.
pub(crate) fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    match &ev.key {
        Key::Text(t) if t == " " => s.toggle_pause(),
        Key::Text(t) if t == "/" => tx.focus(crate::ui::SEARCH_KEY, true),
        Key::Text(t) if t == "n" => s.next(),
        Key::Text(t) if t == "p" => s.previous(),
        Key::Right => s.seek_forward(),
        Key::Left => s.seek_back(),
        Key::Command('q') => tx.quit(),
        _ => return false,
    }
    true
}
