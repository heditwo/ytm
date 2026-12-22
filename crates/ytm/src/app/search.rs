use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use rune::{Latest, TextEdit, Waker};
use ytm_core::{SearchFilter, SearchResults, Track};

use super::State;

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(180);
const SUGGESTION_DEBOUNCE: Duration = Duration::from_millis(120);

/// Search results, the active filter and the search box suggestions.
pub(crate) struct Search {
    pub(crate) filter: SearchFilter,
    pub(crate) results: Arc<SearchResults>,
    pub(crate) loading: bool,
    pub(crate) suggestions: Arc<Vec<String>>,
    pub(crate) suggestions_open: bool,
    pub(crate) suggestion_index: Option<usize>,
    pub(crate) active_query: String,
    requested_query: String,
    results_channel: Latest<Result<(SearchResults, String, SearchFilter), String>>,
    suggestions_channel: Latest<Result<(Vec<String>, String), String>>,
}

impl Default for Search {
    fn default() -> Self {
        Self {
            filter: SearchFilter::Top,
            results: Arc::default(),
            loading: false,
            suggestions: Arc::default(),
            suggestions_open: false,
            suggestion_index: None,
            active_query: String::new(),
            requested_query: String::new(),
            results_channel: Latest::default().debounce(SEARCH_DEBOUNCE),
            suggestions_channel: Latest::default().debounce(SUGGESTION_DEBOUNCE),
        }
    }
}

impl Search {
    pub(crate) fn set_waker(&self, waker: Waker) {
        self.results_channel.set_waker(waker.clone());
        self.suggestions_channel.set_waker(waker);
    }

    /// The track list a filtered tab shows, or the top results' songs.
    pub(crate) fn visible_tracks(&self) -> &[Track] {
        match self.filter {
            SearchFilter::Videos => &self.results.videos,
            _ => &self.results.songs,
        }
    }

    pub(crate) fn set_scene(&mut self, results: SearchResults, suggestions: Vec<String>) {
        self.active_query = results.query.clone();
        self.requested_query = results.query.clone();
        self.results = Arc::new(results);
        self.loading = false;
        self.filter = SearchFilter::Top;
        self.suggestions = Arc::new(suggestions);
        self.suggestions_open = false;
        self.suggestion_index = None;
    }
}

impl State {
    pub(crate) fn set_scene_search(&mut self, results: SearchResults, suggestions: Vec<String>) {
        let query = results.query.clone();
        let mut edit = TextEdit::new(query);
        edit.focused = false;
        self.browse.query = edit;
        self.browse.searching = false;
        self.search.set_scene(results, suggestions);
    }

    pub(crate) fn search_changed(&mut self, show_suggestions: bool) {
        let query = self.browse.query.text.trim().to_owned();
        if query.is_empty() {
            self.reset_search();
            return;
        }
        if query != self.search.requested_query {
            self.search.filter = SearchFilter::Top;
        }
        self.request_search(show_suggestions);
    }

    pub(crate) fn set_search_filter(&mut self, filter: SearchFilter) {
        if self.search.filter == filter {
            return;
        }
        self.search.filter = filter;
        self.search.suggestions_open = false;
        self.search.suggestion_index = None;
        if self.browse.has_query() {
            self.request_search(false);
        }
    }

    pub(crate) fn reset_search(&mut self) {
        self.search.results_channel.cancel();
        self.search.suggestions_channel.cancel();
        self.search.results = Arc::default();
        self.search.loading = false;
        self.search.active_query.clear();
        self.search.requested_query.clear();
        self.search.filter = SearchFilter::Top;
        self.search.suggestions = Arc::default();
        self.search.suggestions_open = false;
        self.search.suggestion_index = None;
        self.browse.searching = false;
    }

    fn request_search(&mut self, with_suggestions: bool) {
        let query = self.browse.query.text.trim().to_owned();
        if query.is_empty() {
            self.reset_search();
            return;
        }
        let Some(client) = self.client() else { return };
        let filter = self.search.filter;
        self.search.requested_query = query.clone();
        self.search.loading = true;
        self.browse.searching = true;
        self.search.suggestions_open = with_suggestions;
        self.search.suggestion_index = None;
        self.search.results_channel.request((query.clone(), filter), move |(q, f)| {
            client.catalog().search_filtered(&q, f).map(|results| (results, q, f)).map_err(|err| err.to_string())
        });
        if with_suggestions {
            let Some(client) = self.client() else { return };
            self.search.suggestions_channel.request(query.clone(), move |q| {
                client
                    .catalog()
                    .search_suggestions(&q)
                    .map(|suggestions| (suggestions, q))
                    .map_err(|err| err.to_string())
            });
        }
    }

    pub(crate) fn close_suggestions(&mut self) {
        self.search.suggestions_open = false;
        self.search.suggestion_index = None;
    }

    pub(crate) fn move_suggestion(&mut self, delta: isize) -> bool {
        let len = self.search.suggestions.len();
        if len == 0 || !self.search.suggestions_open {
            return false;
        }
        let next = match (self.search.suggestion_index, delta) {
            (None, delta) if delta > 0 => 0,
            (None, _) => len - 1,
            (Some(index), delta) => (index as isize + delta).rem_euclid(len as isize) as usize,
        };
        self.search.suggestion_index = Some(next);
        true
    }

    pub(crate) fn accept_suggestion(&mut self) {
        let Some(index) = self.search.suggestion_index else { return };
        let Some(text) = self.search.suggestions.get(index).cloned() else { return };
        self.set_search_text(text);
    }

    pub(crate) fn set_search_text(&mut self, text: String) {
        self.browse.query.replace_text(text);
        let end = self.browse.query.text.len();
        self.browse.query.anchor = end;
        self.browse.query.focus = end;
        self.search_changed(false);
        self.close_suggestions();
    }

    pub(crate) fn search_rows_visible(&mut self, rows: Range<usize>) {
        let tracks = self.search.visible_tracks();
        let end = rows.end.min(tracks.len());
        let start = rows.start.min(end);
        let covers: Vec<String> = tracks[start..end].iter().filter_map(|track| track.cover.clone()).collect();
        self.fetch_artwork(covers);
    }

    /// Takes finished search and suggestion answers; returns whether anything changed.
    pub(super) fn take_search_updates(&mut self) -> bool {
        let mut changed = false;
        if let Some(found) = self.search.results_channel.take() {
            changed = true;
            match found {
                Ok((results, query, filter)) => {
                    if query == self.browse.query.text.trim() && filter == self.search.filter {
                        let covers = search_covers(&results);
                        self.search.active_query = query;
                        self.search.loading = false;
                        self.browse.searching = false;
                        self.search.results = Arc::new(results);
                        self.fetch_artwork(covers);
                    }
                }
                Err(err) => {
                    self.search.loading = false;
                    self.browse.searching = false;
                    self.error = Some(err);
                }
            }
        }
        if let Some(found) = self.search.suggestions_channel.take() {
            changed = true;
            if let Ok((suggestions, query)) = found
                && query == self.browse.query.text.trim()
            {
                self.search.suggestions = Arc::new(suggestions);
                if self.search.suggestions.is_empty() {
                    self.search.suggestion_index = None;
                } else if let Some(index) = self.search.suggestion_index
                    && index >= self.search.suggestions.len()
                {
                    self.search.suggestion_index = Some(self.search.suggestions.len() - 1);
                }
            }
        }
        changed
    }
}

fn search_covers(results: &SearchResults) -> Vec<String> {
    let mut covers = Vec::new();
    if let Some(cover) = results.top_cover() {
        covers.push(cover.to_owned());
    }
    covers.extend(results.songs.iter().take(12).filter_map(|track| track.cover.clone()));
    covers.extend(results.videos.iter().take(12).filter_map(|track| track.cover.clone()));
    covers.extend(results.albums.iter().take(18).filter_map(|album| album.cover.clone()));
    covers.extend(results.artists.iter().take(18).filter_map(|artist| artist.cover.clone()));
    covers.extend(results.playlists.iter().take(18).filter_map(|playlist| playlist.cover.clone()));
    covers
}
