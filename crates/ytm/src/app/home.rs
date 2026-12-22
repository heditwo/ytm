use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ytm_core::{Shelf, ShelfItem};

use super::{State, spawn};

const HOME_MAX_AGE: Duration = Duration::from_secs(10 * 60);
const TRACK_SHELF_LIMIT: usize = 8;

#[derive(Default)]
pub(crate) struct Home {
    pub(crate) shelves: Arc<Vec<Shelf>>,
    refreshed_at: Option<Instant>,
    loading: bool,
    generation: u64,
    visible: HashSet<usize>,
    ranges: HashMap<usize, Range<usize>>,
}

impl Home {
    fn is_stale(&self, now: Instant) -> bool {
        match self.refreshed_at {
            Some(at) => now.saturating_duration_since(at) > HOME_MAX_AGE,
            None => true,
        }
    }

    fn begin_refresh(&mut self, now: Instant) -> Option<u64> {
        if self.loading || !self.is_stale(now) {
            return None;
        }
        self.loading = true;
        self.generation = self.generation.wrapping_add(1);
        Some(self.generation)
    }

    fn finish_refresh(&mut self, generation: u64, result: Result<Vec<Shelf>, String>, now: Instant) -> Option<String> {
        if self.generation != generation || !self.loading {
            return None;
        }
        self.loading = false;
        match result {
            Ok(shelves) => {
                // The shelves stay on screen through a refresh, so Rune does not report them
                // visible again: keep what is visible, minus shelves that no longer exist.
                self.visible.retain(|&shelf| shelf < shelves.len());
                self.ranges.retain(|&shelf, _| shelf < shelves.len());
                self.shelves = Arc::new(shelves);
                self.refreshed_at = Some(now);
                None
            }
            Err(err) => Some(err),
        }
    }

    /// The account changed: the shelves on screen belong to the old one, so the next
    /// `ensure_home` fetches again and any refresh in flight is dropped.
    pub(crate) fn invalidate(&mut self) {
        self.refreshed_at = None;
        self.loading = false;
        self.generation = self.generation.wrapping_add(1);
    }

    pub(crate) fn set_cached(&mut self, shelves: Vec<Shelf>) {
        self.shelves = Arc::new(shelves);
    }

    pub(crate) fn set_scene(&mut self, shelves: Vec<Shelf>) {
        self.shelves = Arc::new(shelves);
        self.refreshed_at = Some(Instant::now());
        self.loading = false;
        self.visible.clear();
        self.ranges.clear();
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.loading
    }
}

impl State {
    pub(crate) fn ensure_home(&mut self) {
        let Some(client) = self.client() else { return };
        let Some(generation) = self.home.begin_refresh(Instant::now()) else { return };
        let handle = self.handle.clone();
        spawn("ytm-home", move || {
            let result = client.discover().home();
            let expired = matches!(result, Err(ytm_core::Error::SessionExpired));
            let result = result.map_err(|err| (err.to_string(), err.is_offline()));
            handle.update(move |s, _| {
                if expired {
                    s.home.loading = false;
                    s.account.signed_in = false;
                    s.error = Some("Your YouTube session has expired. Sign in again to see your music.".into());
                    return;
                }
                let offline = result.as_ref().err().is_some_and(|(_, offline)| *offline);
                let result = result.map_err(|(message, _)| message);
                match s.home.finish_refresh(generation, result, Instant::now()) {
                    Some(err) => {
                        if offline {
                            s.offline = true;
                        }
                        s.error = Some(format!("Could not load home: {err}"));
                    }
                    None => {
                        s.offline = false;
                        s.fetch_visible_home_covers();
                    }
                }
            });
        });
    }

    pub(crate) fn home_shelf_visible(&mut self, shelf: usize, on: bool) {
        if !on {
            self.home.visible.remove(&shelf);
            return;
        }
        if !self.home.visible.insert(shelf) {
            return;
        }
        let Some(data) = self.home.shelves.get(shelf) else { return };
        if data.items.iter().all(|item| matches!(item, ShelfItem::Track(_))) {
            self.fetch_shelf_covers(shelf, 0..TRACK_SHELF_LIMIT);
        } else if let Some(cols) = self.home.ranges.get(&shelf).cloned() {
            self.fetch_shelf_covers(shelf, cols);
        }
    }

    pub(crate) fn home_cols_visible(&mut self, shelf: usize, cols: Range<usize>) {
        self.home.ranges.insert(shelf, cols.clone());
        if self.home.visible.contains(&shelf) {
            self.fetch_shelf_covers(shelf, cols);
        }
    }

    /// New shelves can put new cards where the old ones were, so ask for what is on screen.
    fn fetch_visible_home_covers(&mut self) {
        let visible: Vec<usize> = self.home.visible.iter().copied().collect();
        for shelf in visible {
            let cols = self.home.ranges.get(&shelf).cloned().unwrap_or(0..TRACK_SHELF_LIMIT);
            self.fetch_shelf_covers(shelf, cols);
        }
    }

    fn fetch_shelf_covers(&mut self, shelf: usize, cols: Range<usize>) {
        let Some(data) = self.home.shelves.get(shelf) else { return };
        let covers: Vec<String> = if data.items.iter().all(|item| matches!(item, ShelfItem::Track(_))) {
            data.items
                .iter()
                .filter_map(|item| match item {
                    ShelfItem::Track(track) => track.cover.clone(),
                    ShelfItem::Collection(_) => None,
                })
                .take(TRACK_SHELF_LIMIT)
                .collect()
        } else {
            let range = cols.start.min(data.items.len())..cols.end.min(data.items.len());
            data.items[range]
                .iter()
                .filter_map(|item| match item {
                    ShelfItem::Track(track) => track.cover.clone(),
                    ShelfItem::Collection(collection) => collection.cover.clone(),
                })
                .collect()
        };
        self.fetch_artwork(covers);
    }
}
