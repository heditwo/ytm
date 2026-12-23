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
                // Keep visible shelves through refresh; drop removed ones.
                self.visible.retain(|&shelf| shelf < shelves.len());
                self.ranges.retain(|&shelf, _| shelf < shelves.len());
                self.shelves = Arc::new(shelves);
                self.refreshed_at = Some(now);
                None
            }
            Err(err) => Some(err),
        }
    }

    /// Drops the current shelves and any refresh in flight.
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
        if self.account.session_expired {
            return;
        }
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
                    if s.account.mark_session_expired() {
                        s.error = Some("Session expired. Sign in again.".into());
                    }
                    return;
                }
                let offline = result.as_ref().err().is_some_and(|(_, offline)| *offline);
                let result = result.map_err(|(message, _)| message);
                match s.home.finish_refresh(generation, result, Instant::now()) {
                    Some(err) => {
                        if offline {
                            s.offline = true;
                        }
                        s.error = Some(format!("Couldn't load home: {err}"));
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

    /// Re-requests covers because new shelves can move cards.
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
