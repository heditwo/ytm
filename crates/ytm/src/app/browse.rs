use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::{Latest, TextEdit, Waker};
use ytm_core::Track;

use super::{State, spawn, unique_keys};

const RECENT_LIMIT: usize = 500;
const SEARCH_DEBOUNCE: Duration = Duration::from_millis(200);
const MAX_AGE: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LibraryTab {
    Recent,
    Liked,
}

/// The track lists that can be on screen.
#[derive(Debug, Clone, Copy)]
pub(crate) enum TrackList {
    Browse,
    Collection,
    Queue,
}

#[derive(Default)]
struct TabData {
    tracks: Arc<Vec<Track>>,
    /// `None` until a network refresh finishes, so data loaded from SQLite is refreshed too.
    refreshed_at: Option<Instant>,
    generation: u64,
    loading: bool,
    /// The in-flight refresh has no cached list, so its pages show as they arrive.
    streaming: bool,
}

impl TabData {
    fn is_stale(&self, now: Instant) -> bool {
        match self.refreshed_at {
            Some(at) => now.saturating_duration_since(at) > MAX_AGE,
            None => true,
        }
    }
}

/// Search results and the two library lists.
pub(crate) struct Browse {
    pub(crate) query: TextEdit,
    search: Latest<Result<Vec<Track>, String>>,
    pub(crate) searching: bool,
    /// The library tab shown when there is no query.
    pub(crate) tab: Option<LibraryTab>,
    recent: TabData,
    liked: TabData,
    results: Arc<Vec<Track>>,
    /// Tracks of the active list: search results, or the active library tab.
    pub(crate) tracks: Arc<Vec<Track>>,
    /// Unique row keys matching `tracks`, so repeated tracks still get distinct rows.
    pub(crate) keys: Arc<Vec<String>>,
    /// Heading for search results.
    pub(crate) title: String,
    played_id: Option<String>,
}

impl Default for Browse {
    fn default() -> Self {
        Self {
            query: TextEdit::new(""),
            search: Latest::default().debounce(SEARCH_DEBOUNCE),
            searching: false,
            tab: None,
            recent: TabData::default(),
            liked: TabData::default(),
            results: Arc::default(),
            tracks: Arc::default(),
            keys: Arc::default(),
            title: String::new(),
            played_id: None,
        }
    }
}

impl Browse {
    pub(crate) fn has_query(&self) -> bool {
        !self.query.text.trim().is_empty()
    }

    fn shows_library(&self, tab: LibraryTab) -> bool {
        !self.has_query() && self.tab == Some(tab)
    }

    fn tab_data(&self, tab: LibraryTab) -> &TabData {
        match tab {
            LibraryTab::Recent => &self.recent,
            LibraryTab::Liked => &self.liked,
        }
    }

    fn tab_data_mut(&mut self, tab: LibraryTab) -> &mut TabData {
        match tab {
            LibraryTab::Recent => &mut self.recent,
            LibraryTab::Liked => &mut self.liked,
        }
    }

    fn sync_tracks(&mut self) {
        let tracks = if self.has_query() {
            Arc::clone(&self.results)
        } else {
            match self.tab {
                Some(tab) => Arc::clone(&self.tab_data(tab).tracks),
                None => Arc::default(),
            }
        };
        self.keys = Arc::new(unique_keys(tracks.iter().map(|track| track.id.as_str())));
        self.tracks = tracks;
    }

    /// Shows the cached list for `tab` at once, or clears the list for pages without one.
    pub(crate) fn select_tab(&mut self, tab: Option<LibraryTab>) {
        self.tab = tab;
        self.sync_tracks();
    }

    pub(crate) fn clear_query(&mut self) {
        self.query.clear();
        self.search.cancel();
        self.searching = false;
        self.sync_tracks();
    }

    pub(crate) fn set_results(&mut self, tracks: Vec<Track>, title: String) {
        self.title = title;
        self.results = Arc::new(tracks);
        self.sync_tracks();
    }

    pub(crate) fn set_liked_cache(&mut self, tracks: Vec<Track>) {
        self.liked.tracks = Arc::new(tracks);
        self.liked.refreshed_at = None;
        self.liked.generation = self.liked.generation.wrapping_add(1);
        self.liked.loading = false;
        self.liked.streaming = false;
        self.sync_tracks();
    }

    fn mark_stale(&mut self, tab: LibraryTab) {
        self.tab_data_mut(tab).refreshed_at = None;
    }

    fn begin_refresh(&mut self, tab: LibraryTab, now: Instant) -> Option<u64> {
        let data = self.tab_data_mut(tab);
        if data.loading || !data.is_stale(now) {
            return None;
        }
        data.loading = true;
        data.streaming = data.tracks.is_empty();
        data.generation = data.generation.wrapping_add(1);
        Some(data.generation)
    }

    fn append_liked_page(&mut self, generation: u64, page: Vec<Track>) {
        if self.liked.generation != generation || !self.liked.loading {
            return;
        }
        // With a cached list, pages accumulate off-screen so the refresh replaces it at once.
        if !self.liked.streaming {
            return;
        }
        let visible = self.shows_library(LibraryTab::Liked);
        let old = std::mem::take(&mut self.liked.tracks);
        let mut tracks = match Arc::try_unwrap(old) {
            Ok(tracks) => tracks,
            Err(shared) => shared.as_ref().clone(),
        };
        tracks.extend(page);
        self.liked.tracks = Arc::new(tracks);
        if visible {
            self.sync_tracks();
        }
    }

    fn finish_refresh(
        &mut self,
        tab: LibraryTab,
        generation: u64,
        result: Result<Vec<Track>, String>,
        now: Instant,
    ) -> Option<String> {
        let visible = self.shows_library(tab);
        {
            let data = self.tab_data_mut(tab);
            if data.generation != generation || !data.loading {
                return None;
            }
            data.loading = false;
            data.streaming = false;
            match result {
                Ok(tracks) => {
                    data.tracks = Arc::new(tracks);
                    data.refreshed_at = Some(now);
                }
                Err(err) => return Some(err),
            }
        }
        if visible {
            self.sync_tracks();
        }
        None
    }

    pub(super) fn set_waker(&self, waker: Waker) {
        self.search.set_waker(waker);
    }

    pub(crate) fn covers(&self, rows: Range<usize>) -> Vec<String> {
        let rows = rows.start.min(self.tracks.len())..rows.end.min(self.tracks.len());
        self.tracks[rows].iter().filter_map(|track| track.cover.clone()).collect()
    }
}

impl State {
    /// Shows a library tab from its cache at once, and refreshes it in the background if stale.
    pub(crate) fn show_library(&mut self, tab: LibraryTab) {
        let page = match tab {
            LibraryTab::Recent => super::Page::Recent,
            LibraryTab::Liked => super::Page::Liked,
        };
        self.navigate(page);
    }

    pub(crate) fn ensure_library(&mut self, tab: LibraryTab) {
        let Some(client) = self.client() else { return };
        let Some(generation) = self.browse.begin_refresh(tab, Instant::now()) else { return };
        let handle = self.handle.clone();
        match tab {
            LibraryTab::Recent => spawn("ytm-recent", move || {
                let result = client.library().recent(RECENT_LIMIT).map_err(|err| err.to_string());
                handle.update(move |s, _| s.finish_library(tab, generation, result));
            }),
            LibraryTab::Liked => spawn("ytm-liked", move || {
                let mut all = Vec::new();
                let result = client.catalog().liked_pages(|page| {
                    all.extend_from_slice(page);
                    let page = page.to_vec();
                    let handle = handle.clone();
                    handle.update(move |s, _| s.browse.append_liked_page(generation, page));
                });
                let result = match result {
                    Ok(()) => {
                        if let Err(err) = client.library().save_liked(&all) {
                            eprintln!("ytm: could not save liked songs: {err}");
                        }
                        Ok(all)
                    }
                    Err(err) => Err(err.to_string()),
                };
                handle.update(move |s, _| s.finish_library(LibraryTab::Liked, generation, result));
            }),
        }
    }

    fn finish_library(&mut self, tab: LibraryTab, generation: u64, result: Result<Vec<Track>, String>) {
        if let Some(err) = self.browse.finish_refresh(tab, generation, result, Instant::now()) {
            self.error = Some(err);
        }
    }

    /// Marks Recently played stale once the current track's play has been saved.
    pub(crate) fn sync_played(&mut self) -> bool {
        let id = self.playback.now_playing().map(|t| t.id.as_str());
        if id == self.browse.played_id.as_deref() {
            return false;
        }
        // `record_play` runs right after mpv loads; wait until the stream is open or failed.
        if id.is_some() && self.playback.buffering {
            return false;
        }
        let played = id.is_some();
        self.browse.played_id = id.map(str::to_owned);
        if !played {
            return false;
        }
        self.browse.mark_stale(LibraryTab::Recent);
        if self.browse.shows_library(LibraryTab::Recent) {
            self.ensure_library(LibraryTab::Recent);
            return true;
        }
        false
    }

    pub(crate) fn query_changed(&mut self) {
        if !self.browse.has_query() {
            self.browse.search.cancel();
            self.browse.searching = false;
            self.browse.sync_tracks();
            self.enter_current_page();
            return;
        }
        let Some(client) = self.client() else { return };
        self.browse.searching = true;
        self.browse.sync_tracks();
        let query = self.browse.query.text.trim().to_owned();
        self.browse.search.request(query, move |q| client.catalog().search(&q).map_err(|e| e.to_string()));
    }

    /// Returns whether results arrived.
    pub(super) fn take_search_results(&mut self) -> bool {
        let Some(found) = self.browse.search.take() else { return false };
        self.browse.searching = false;
        match found {
            Ok(tracks) => {
                let title = format!("Songs for “{}”", self.browse.query.text.trim());
                self.browse.set_results(tracks, title);
            }
            Err(err) => self.error = Some(err),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("Title {id}"),
            artists: "Artist".into(),
            album: None,
            duration: Some(180),
            cover: None,
        }
    }

    fn ids(tracks: &[Track]) -> Vec<&str> {
        tracks.iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn switching_tabs_shows_the_cached_list_immediately() {
        let mut browse = Browse::default();
        let now = Instant::now();
        browse.recent.tracks = Arc::new(vec![track("r1")]);
        browse.recent.refreshed_at = Some(now);
        browse.set_liked_cache(vec![track("l1"), track("l2")]);

        browse.select_tab(Some(LibraryTab::Recent));
        assert_eq!(ids(&browse.tracks), ["r1"]);

        browse.select_tab(Some(LibraryTab::Liked));
        assert_eq!(ids(&browse.tracks), ["l1", "l2"]);

        browse.select_tab(Some(LibraryTab::Recent));
        assert_eq!(ids(&browse.tracks), ["r1"]);
        assert_eq!(browse.liked.tracks.len(), 2);
    }

    #[test]
    fn staleness_decides_whether_to_refresh() {
        let mut browse = Browse::default();
        let now = Instant::now();
        assert!(browse.recent.is_stale(now));

        let generation = browse.begin_refresh(LibraryTab::Recent, now).unwrap();
        assert!(browse.begin_refresh(LibraryTab::Recent, now).is_none());
        assert!(browse.finish_refresh(LibraryTab::Recent, generation, Ok(vec![track("a")]), now).is_none());

        assert!(!browse.recent.is_stale(now + MAX_AGE));
        assert!(browse.begin_refresh(LibraryTab::Recent, now + MAX_AGE).is_none());

        let later = now + MAX_AGE + Duration::from_secs(1);
        assert!(browse.recent.is_stale(later));
        assert!(browse.begin_refresh(LibraryTab::Recent, later).is_some());
    }

    #[test]
    fn liked_pages_show_while_empty_then_stay_whole_when_cached() {
        let mut browse = Browse::default();
        browse.select_tab(Some(LibraryTab::Liked));
        let now = Instant::now();
        let generation = browse.begin_refresh(LibraryTab::Liked, now).unwrap();
        browse.append_liked_page(generation, vec![track("a")]);
        assert_eq!(ids(&browse.tracks), ["a"]);
        browse.append_liked_page(generation, vec![track("b")]);
        assert_eq!(ids(&browse.tracks), ["a", "b"]);
        browse.finish_refresh(LibraryTab::Liked, generation, Ok(vec![track("a"), track("b")]), now);
        assert_eq!(ids(&browse.tracks), ["a", "b"]);

        let later = now + MAX_AGE + Duration::from_secs(1);
        let generation = browse.begin_refresh(LibraryTab::Liked, later).unwrap();
        browse.append_liked_page(generation, vec![track("x")]);
        assert_eq!(ids(&browse.tracks), ["a", "b"], "a cached list waits for the full refresh");
        browse.finish_refresh(LibraryTab::Liked, generation, Ok(vec![track("x")]), later);
        assert_eq!(ids(&browse.tracks), ["x"]);
    }

    #[test]
    fn stale_refresh_results_are_ignored() {
        let mut browse = Browse::default();
        let now = Instant::now();
        let old = browse.begin_refresh(LibraryTab::Liked, now).unwrap();
        browse.set_liked_cache(vec![track("cached")]);
        let fresh = browse.begin_refresh(LibraryTab::Liked, now).unwrap();
        browse.append_liked_page(old, vec![track("old")]);
        browse.finish_refresh(LibraryTab::Liked, old, Ok(vec![track("old")]), now);
        assert_eq!(ids(&browse.liked.tracks), ["cached"]);
        browse.append_liked_page(fresh, vec![track("new")]);
        assert_eq!(ids(&browse.liked.tracks), ["cached"], "cached list holds until the new refresh completes");
        browse.finish_refresh(LibraryTab::Liked, fresh, Ok(vec![track("new")]), now);
        assert_eq!(ids(&browse.liked.tracks), ["new"]);
    }

    #[test]
    fn search_results_with_repeated_tracks_get_unique_row_keys() {
        let mut browse = Browse { query: TextEdit::new("daft punk"), ..Browse::default() };
        browse.set_results(vec![track("a"), track("b"), track("a"), track("a")], "Results".into());
        let keys: Vec<&str> = browse.keys.iter().map(String::as_str).collect();
        assert_eq!(keys, ["a", "b", "a#2", "a#3"]);
    }
}
