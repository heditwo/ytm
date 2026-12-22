//! The Explore page and genre pages: show cached data at once, refresh after an hour.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ytm_core::{ExplorePage, Genre, GenrePage, Shelf, ShelfItem};

use super::{Page, State, spawn};

const MAX_AGE: Duration = Duration::from_secs(60 * 60);
const TRACK_SHELF_LIMIT: usize = 8;
const MAX_GENRE_PAGES: usize = 16;

#[derive(Default)]
struct ShelfView {
    visible: HashSet<usize>,
    ranges: HashMap<usize, Range<usize>>,
}

impl ShelfView {
    fn clear(&mut self) {
        self.visible.clear();
        self.ranges.clear();
    }

    fn retain(&mut self, shelf_count: usize) {
        self.visible.retain(|&shelf| shelf < shelf_count);
        self.ranges.retain(|&shelf, _| shelf < shelf_count);
    }
}

#[derive(Default)]
pub(crate) struct GenreState {
    pub(crate) title: String,
    pub(crate) shelves: Arc<Vec<Shelf>>,
    refreshed_at: Option<Instant>,
    loading: bool,
    generation: u64,
    view: ShelfView,
}

impl GenreState {
    fn is_stale(&self, now: Instant) -> bool {
        match self.refreshed_at {
            Some(at) => now.saturating_duration_since(at) > MAX_AGE,
            None => true,
        }
    }
}

#[derive(Default)]
pub(crate) struct Explore {
    pub(crate) shelves: Arc<Vec<Shelf>>,
    pub(crate) genres: Arc<Vec<Genre>>,
    refreshed_at: Option<Instant>,
    loading: bool,
    generation: u64,
    view: ShelfView,
    pub(crate) genre_pages: HashMap<String, GenreState>,
    genre_order: VecDeque<String>,
}

impl Explore {
    fn is_stale(&self, now: Instant) -> bool {
        match self.refreshed_at {
            Some(at) => now.saturating_duration_since(at) > MAX_AGE,
            None => true,
        }
    }

    pub(crate) fn is_loading(&self) -> bool {
        self.loading
    }

    pub(crate) fn set_cached(&mut self, page: ExplorePage) {
        self.shelves = Arc::new(page.shelves);
        self.genres = Arc::new(page.genres);
    }

    pub(crate) fn set_scene(&mut self, page: ExplorePage) {
        self.shelves = Arc::new(page.shelves);
        self.genres = Arc::new(page.genres);
        self.refreshed_at = Some(Instant::now());
        self.loading = false;
        self.view.clear();
        self.genre_pages.clear();
        self.genre_order.clear();
    }

    fn touch_genre(&mut self, id: &str) {
        if !self.genre_pages.contains_key(id) {
            return;
        }
        self.genre_order.retain(|existing| existing != id);
        self.genre_order.push_back(id.to_owned());
    }

    fn genre_slot(&mut self, id: &str) -> &mut GenreState {
        if !self.genre_pages.contains_key(id) {
            while self.genre_pages.len() >= MAX_GENRE_PAGES {
                if self.genre_order.is_empty() {
                    self.genre_order.extend(self.genre_pages.keys().cloned());
                }
                let victim = self
                    .genre_order
                    .iter()
                    .position(|gid| self.genre_pages.get(gid).is_some_and(|entry| !entry.loading))
                    .or_else(|| self.genre_order.iter().position(|gid| self.genre_pages.contains_key(gid)))
                    .and_then(|index| self.genre_order.remove(index));
                let Some(victim) = victim else { break };
                self.genre_pages.remove(&victim);
            }
            self.genre_pages.insert(id.to_owned(), GenreState::default());
        }
        self.touch_genre(id);
        self.genre_pages.get_mut(id).expect("genre entry was just inserted")
    }

    pub(crate) fn genre(&self, id: &str) -> Option<&GenreState> {
        self.genre_pages.get(id)
    }

    pub(crate) fn genre_is_loading(&self, id: &str) -> bool {
        self.genre_pages.get(id).is_none_or(|entry| entry.loading)
    }
}

fn shelf_covers(shelves: &[Shelf], shelf: usize, cols: Range<usize>) -> Vec<String> {
    let Some(data) = shelves.get(shelf) else { return Vec::new() };
    if data.items.iter().all(|item| matches!(item, ShelfItem::Track(_))) {
        return data
            .items
            .iter()
            .filter_map(|item| match item {
                ShelfItem::Track(track) => track.cover.clone(),
                ShelfItem::Collection(_) => None,
            })
            .take(TRACK_SHELF_LIMIT)
            .collect();
    }
    let range = cols.start.min(data.items.len())..cols.end.min(data.items.len());
    data.items[range]
        .iter()
        .filter_map(|item| match item {
            ShelfItem::Track(track) => track.cover.clone(),
            ShelfItem::Collection(collection) => collection.cover.clone(),
        })
        .collect()
}

impl State {
    pub(crate) fn open_genre(&mut self, id: &str, title: &str) {
        self.navigate(Page::Genre { id: id.to_owned(), title: title.to_owned() });
    }

    pub(crate) fn ensure_explore(&mut self) {
        let Some(client) = self.client() else { return };
        let now = Instant::now();
        if self.explore.loading || !self.explore.is_stale(now) {
            return;
        }
        self.explore.loading = true;
        self.explore.generation = self.explore.generation.wrapping_add(1);
        let generation = self.explore.generation;
        let handle = self.handle.clone();
        spawn("ytm-explore", move || {
            let result = client.explore().explore().map_err(|err| err.to_string());
            handle.update(move |s, _| {
                if let Some(err) = s.finish_explore(generation, result) {
                    s.error = Some(format!("Could not load Explore: {err}"));
                }
            });
        });
    }

    fn finish_explore(&mut self, generation: u64, result: Result<ExplorePage, String>) -> Option<String> {
        if self.explore.generation != generation || !self.explore.loading {
            return None;
        }
        self.explore.loading = false;
        match result {
            Ok(page) => {
                self.explore.shelves = Arc::new(page.shelves);
                self.explore.genres = Arc::new(page.genres);
                self.explore.refreshed_at = Some(Instant::now());
                self.explore.view.retain(self.explore.shelves.len());
                self.fetch_visible_explore_covers();
                None
            }
            Err(err) => Some(err),
        }
    }

    pub(crate) fn explore_shelf_visible(&mut self, shelf: usize, on: bool) {
        if !on {
            self.explore.view.visible.remove(&shelf);
            return;
        }
        if !self.explore.view.visible.insert(shelf) {
            return;
        }
        let cols = self.explore.view.ranges.get(&shelf).cloned().unwrap_or(0..TRACK_SHELF_LIMIT);
        let covers = shelf_covers(&self.explore.shelves, shelf, cols);
        self.fetch_artwork(covers);
    }

    pub(crate) fn explore_cols_visible(&mut self, shelf: usize, cols: Range<usize>) {
        self.explore.view.ranges.insert(shelf, cols.clone());
        if !self.explore.view.visible.contains(&shelf) {
            return;
        }
        let covers = shelf_covers(&self.explore.shelves, shelf, cols);
        self.fetch_artwork(covers);
    }

    fn fetch_visible_explore_covers(&mut self) {
        let visible: Vec<usize> = self.explore.view.visible.iter().copied().collect();
        for shelf in visible {
            let cols = self.explore.view.ranges.get(&shelf).cloned().unwrap_or(0..TRACK_SHELF_LIMIT);
            let covers = shelf_covers(&self.explore.shelves, shelf, cols);
            self.fetch_artwork(covers);
        }
    }

    pub(crate) fn ensure_genre(&mut self, id: &str) {
        let Some(client) = self.client() else { return };
        let now = Instant::now();
        if let Some(existing) = self.explore.genre_pages.get(id) {
            if existing.loading {
                return;
            }
            if !existing.is_stale(now) {
                self.explore.touch_genre(id);
                return;
            }
        }
        let entry = self.explore.genre_slot(id);
        if entry.loading {
            return;
        }
        if entry.title.is_empty()
            && let Page::Genre { title, .. } = &self.nav.page
        {
            entry.title = title.clone();
        }
        entry.loading = true;
        entry.generation = entry.generation.wrapping_add(1);
        let generation = entry.generation;
        let id_owned = id.to_owned();
        let handle = self.handle.clone();
        spawn("ytm-genre", move || {
            if let Some(cached) = client.explore().cached_genre(&id_owned) {
                let handle = handle.clone();
                let id = id_owned.clone();
                handle.update(move |s, _| s.install_cached_genre(&id, generation, cached));
            }
            let result = client.explore().genre(&id_owned).map_err(|err| err.to_string());
            handle.update(move |s, _| {
                if let Some(err) = s.finish_genre(&id_owned, generation, result) {
                    s.error = Some(format!("Could not load genre: {err}"));
                }
            });
        });
    }

    fn install_cached_genre(&mut self, id: &str, generation: u64, page: GenrePage) {
        let Some(entry) = self.explore.genre_pages.get_mut(id) else { return };
        if entry.generation != generation || !entry.loading || !entry.shelves.is_empty() {
            return;
        }
        if !page.title.is_empty() {
            entry.title = page.title;
        }
        entry.shelves = Arc::new(page.shelves);
    }

    fn finish_genre(&mut self, id: &str, generation: u64, result: Result<GenrePage, String>) -> Option<String> {
        let entry = self.explore.genre_pages.get_mut(id)?;
        if entry.generation != generation || !entry.loading {
            return None;
        }
        entry.loading = false;
        match result {
            Ok(page) => {
                if !page.title.is_empty() {
                    entry.title = page.title;
                }
                entry.shelves = Arc::new(page.shelves);
                entry.refreshed_at = Some(Instant::now());
                let shelf_count = entry.shelves.len();
                entry.view.retain(shelf_count);
                self.fetch_visible_genre_covers(id);
                None
            }
            Err(err) => Some(err),
        }
    }

    pub(crate) fn genre_shelf_visible(&mut self, id: &str, shelf: usize, on: bool) {
        let cols = {
            let Some(entry) = self.explore.genre_pages.get_mut(id) else { return };
            if !on {
                entry.view.visible.remove(&shelf);
                return;
            }
            if !entry.view.visible.insert(shelf) {
                return;
            }
            entry.view.ranges.get(&shelf).cloned().unwrap_or(0..TRACK_SHELF_LIMIT)
        };
        let covers =
            self.explore.genre_pages.get(id).map(|entry| shelf_covers(&entry.shelves, shelf, cols)).unwrap_or_default();
        self.fetch_artwork(covers);
    }

    pub(crate) fn genre_cols_visible(&mut self, id: &str, shelf: usize, cols: Range<usize>) {
        let fetch = {
            let Some(entry) = self.explore.genre_pages.get_mut(id) else { return };
            entry.view.ranges.insert(shelf, cols.clone());
            entry.view.visible.contains(&shelf)
        };
        if !fetch {
            return;
        }
        let covers =
            self.explore.genre_pages.get(id).map(|entry| shelf_covers(&entry.shelves, shelf, cols)).unwrap_or_default();
        self.fetch_artwork(covers);
    }

    fn fetch_visible_genre_covers(&mut self, id: &str) {
        let pending: Vec<(usize, Range<usize>)> = self
            .explore
            .genre_pages
            .get(id)
            .map(|entry| {
                entry
                    .view
                    .visible
                    .iter()
                    .map(|&shelf| (shelf, entry.view.ranges.get(&shelf).cloned().unwrap_or(0..TRACK_SHELF_LIMIT)))
                    .collect()
            })
            .unwrap_or_default();
        for (shelf, cols) in pending {
            let covers = self
                .explore
                .genre_pages
                .get(id)
                .map(|entry| shelf_covers(&entry.shelves, shelf, cols))
                .unwrap_or_default();
            self.fetch_artwork(covers);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn genre_cache_keeps_only_sixteen_most_recent_pages() {
        let mut explore = Explore::default();
        for i in 0..50 {
            explore.genre_slot(&format!("genre-{i}"));
        }
        assert_eq!(explore.genre_pages.len(), MAX_GENRE_PAGES);
        assert!(!explore.genre_pages.contains_key("genre-0"));
        assert!(explore.genre_pages.contains_key("genre-49"));
    }
}
