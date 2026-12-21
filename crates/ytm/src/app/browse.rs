use std::ops::Range;
use std::time::Duration;

use rune::{Latest, TextEdit, Waker};
use ytm_core::Track;

use super::{State, spawn};

const RECENT_LIMIT: usize = 500;
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(200);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LibraryTab {
    Recent,
    Liked,
}

/// The two track lists on screen.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TrackList {
    Browse,
    Queue,
}

/// The main list: search results while there is a query, a library tab otherwise.
pub(crate) struct Browse {
    pub(crate) query: TextEdit,
    search: Latest<Result<Vec<Track>, String>>,
    pub(crate) searching: bool,
    pub(crate) tab: LibraryTab,
    pub(crate) tracks: Vec<Track>,
    /// Heading for search results.
    pub(crate) title: String,
}

impl Default for Browse {
    fn default() -> Self {
        Self {
            query: TextEdit::new(""),
            search: Latest::default().debounce(SEARCH_DEBOUNCE),
            searching: false,
            tab: LibraryTab::Recent,
            tracks: Vec::new(),
            title: String::new(),
        }
    }
}

impl Browse {
    pub(crate) fn has_query(&self) -> bool {
        !self.query.text.trim().is_empty()
    }

    pub(super) fn set_waker(&self, waker: Waker) {
        self.search.set_waker(waker);
    }

    pub(super) fn covers(&self, list: TrackList, rows: Range<usize>, queue: &[Track]) -> Vec<String> {
        let tracks = match list {
            TrackList::Browse => &self.tracks,
            TrackList::Queue => queue,
        };
        let rows = rows.start.min(tracks.len())..rows.end.min(tracks.len());
        tracks[rows].iter().filter_map(|t| t.cover.clone()).collect()
    }
}

impl State {
    /// Shows a library tab. The old list stays until the new one arrives, so switching never
    /// flashes an empty list.
    pub(crate) fn show_library(&mut self, tab: LibraryTab) {
        self.browse.tab = tab;
        let Some(client) = self.client() else { return };
        let handle = self.handle.clone();
        spawn("ytm-library", move || {
            let tracks = match tab {
                LibraryTab::Recent => client.library().recent(RECENT_LIMIT),
                LibraryTab::Liked => client.catalog().liked(),
            };
            handle.update(move |s, _| {
                if s.browse.has_query() || s.browse.tab != tab {
                    return;
                }
                match tracks {
                    Ok(tracks) => s.browse.tracks = tracks,
                    Err(err) => s.error = Some(err.to_string()),
                }
            });
        });
    }

    pub(crate) fn query_changed(&mut self) {
        if !self.browse.has_query() {
            self.browse.search.cancel();
            self.browse.searching = false;
            self.show_library(self.browse.tab);
            return;
        }
        let Some(client) = self.client() else { return };
        self.browse.searching = true;
        let query = self.browse.query.text.trim().to_owned();
        self.browse.search.request(query, move |q| client.catalog().search(&q).map_err(|e| e.to_string()));
    }

    /// Returns whether results arrived.
    pub(super) fn take_search_results(&mut self) -> bool {
        let Some(found) = self.browse.search.take() else { return false };
        self.browse.searching = false;
        match found {
            Ok(tracks) => {
                self.browse.title = format!("Songs for “{}”", self.browse.query.text.trim());
                self.browse.tracks = tracks;
            }
            Err(err) => self.error = Some(err),
        }
        true
    }
}
