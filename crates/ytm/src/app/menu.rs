//! The track context menu: which track is open, where from, and where it is anchored.

use rune::PointerPress;
use ytm_core::{CollectionKind, Track};

use super::State;

/// Where a track row lives, so its context menu shows only the edits that apply there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrackOrigin {
    List,
    Queue { index: usize },
    Collection { id: String, index: usize, kind: CollectionKind, owned: bool },
}

#[derive(Clone)]
pub(crate) struct MenuTarget {
    pub(crate) track: Track,
    pub(crate) origin: TrackOrigin,
    pub(crate) at: PointerPress,
}

#[derive(Default)]
pub(crate) struct MenuState {
    pub(crate) target: Option<MenuTarget>,
    pub(crate) playlist_submenu_open: bool,
}

impl State {
    pub(crate) fn open_track_menu(&mut self, track: &Track, origin: TrackOrigin, at: PointerPress) {
        self.menu.target = Some(MenuTarget { track: track.clone(), origin, at });
        self.menu.playlist_submenu_open = false;
    }

    pub(crate) fn close_track_menu(&mut self) {
        self.menu.target = None;
        self.menu.playlist_submenu_open = false;
    }
}
