use std::collections::{HashMap, HashSet, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ytm_core::{Collection, Track};

use super::{Page, State, spawn, unique_keys};

const SAVED_MAX_AGE: Duration = Duration::from_secs(10 * 60);
const MAX_COLLECTIONS: usize = 8;

#[derive(Default)]
struct CollectionTracks {
    tracks: Arc<Vec<Track>>,
    keys: Arc<Vec<String>>,
    loading: bool,
    complete: bool,
    failed: bool,
    generation: u64,
}

impl CollectionTracks {
    fn set(&mut self, tracks: Vec<Track>) {
        self.keys = Arc::new(unique_keys(tracks.iter().map(|track| track.id.as_str())));
        self.tracks = Arc::new(tracks);
    }

    fn append(&mut self, page: &[Track]) {
        let old = std::mem::take(&mut self.tracks);
        let mut tracks = match Arc::try_unwrap(old) {
            Ok(tracks) => tracks,
            Err(shared) => shared.as_ref().clone(),
        };
        tracks.extend_from_slice(page);
        self.keys = Arc::new(unique_keys(tracks.iter().map(|track| track.id.as_str())));
        self.tracks = Arc::new(tracks);
    }
}

#[derive(Default)]
pub(crate) struct Collections {
    pub(crate) saved: Arc<Vec<Collection>>,
    saved_refreshed_at: Option<Instant>,
    saved_loading: bool,
    saved_generation: u64,
    cache: HashMap<String, CollectionTracks>,
    order: VecDeque<String>,
    scene_owned: HashSet<String>,
}

impl Collections {
    fn saved_is_stale(&self, now: Instant) -> bool {
        match self.saved_refreshed_at {
            Some(at) => now.saturating_duration_since(at) > SAVED_MAX_AGE,
            None => true,
        }
    }

    fn begin_saved_refresh(&mut self, now: Instant) -> Option<u64> {
        if self.saved_loading || !self.saved_is_stale(now) {
            return None;
        }
        self.saved_loading = true;
        self.saved_generation = self.saved_generation.wrapping_add(1);
        Some(self.saved_generation)
    }

    fn finish_saved_refresh(
        &mut self,
        generation: u64,
        result: Result<Vec<Collection>, String>,
        now: Instant,
    ) -> Option<String> {
        if self.saved_generation != generation || !self.saved_loading {
            return None;
        }
        self.saved_loading = false;
        match result {
            Ok(collections) => {
                self.saved = Arc::new(collections);
                self.saved_refreshed_at = Some(now);
                None
            }
            Err(err) => Some(err),
        }
    }

    pub(crate) fn set_cached_saved(&mut self, collections: Vec<Collection>) {
        self.saved = Arc::new(collections);
    }

    pub(crate) fn set_scene_saved(&mut self, collections: Vec<Collection>) {
        self.saved = Arc::new(collections);
        self.saved_refreshed_at = Some(Instant::now());
    }

    pub(crate) fn clear_saved(&mut self) {
        self.saved = Arc::default();
        self.saved_refreshed_at = None;
        self.saved_loading = false;
        self.saved_generation = self.saved_generation.wrapping_add(1);
    }

    pub(crate) fn invalidate_saved(&mut self) {
        self.saved_refreshed_at = None;
        self.saved_loading = false;
        self.saved_generation = self.saved_generation.wrapping_add(1);
    }

    fn touch(&mut self, id: &str) {
        if !self.cache.contains_key(id) {
            return;
        }
        self.order.retain(|existing| existing != id);
        self.order.push_back(id.to_owned());
    }

    fn evict_for(&mut self, incoming: &str) {
        while self.cache.len() >= MAX_COLLECTIONS && !self.cache.contains_key(incoming) {
            if self.order.is_empty() {
                self.order.extend(self.cache.keys().cloned());
            }
            let victim = self
                .order
                .iter()
                .position(|id| self.cache.get(id).is_some_and(|entry| !entry.loading))
                .or_else(|| self.order.iter().position(|id| self.cache.contains_key(id)))
                .and_then(|index| self.order.remove(index));
            let Some(victim) = victim else { break };
            self.cache.remove(&victim);
        }
    }

    fn entry_mut(&mut self, id: &str) -> &mut CollectionTracks {
        self.evict_for(id);
        if !self.cache.contains_key(id) {
            self.cache.insert(id.to_owned(), CollectionTracks::default());
        }
        self.touch(id);
        self.cache.get_mut(id).expect("collection entry was just inserted")
    }

    pub(crate) fn forget(&mut self, id: &str) {
        if let Some(entry) = self.cache.get_mut(id) {
            entry.generation = entry.generation.wrapping_add(1);
            entry.loading = false;
            entry.complete = true;
        }
        self.cache.remove(id);
        self.order.retain(|existing| existing != id);
    }

    pub(crate) fn reset_collection(&mut self, id: &str) {
        let entry = self.entry_mut(id);
        entry.tracks = Arc::default();
        entry.keys = Arc::default();
        entry.loading = false;
        entry.complete = false;
        entry.failed = false;
    }

    pub(crate) fn mark_scene_owned(&mut self, id: &str) {
        self.scene_owned.insert(id.to_owned());
    }

    fn begin_collection(&mut self, id: &str) -> Option<u64> {
        let entry = self.entry_mut(id);
        if entry.loading || entry.complete {
            return None;
        }
        if entry.failed {
            entry.tracks = Arc::default();
            entry.keys = Arc::default();
            entry.failed = false;
        }
        entry.loading = true;
        entry.generation = entry.generation.wrapping_add(1);
        Some(entry.generation)
    }

    pub(crate) fn append_page(&mut self, id: &str, generation: u64, page: &[Track]) {
        self.touch(id);
        let Some(entry) = self.cache.get_mut(id) else { return };
        if entry.generation != generation || (!entry.loading && !entry.complete) {
            return;
        }
        entry.append(page);
    }

    pub(crate) fn finish_collection(
        &mut self,
        id: &str,
        generation: u64,
        result: Result<(), String>,
    ) -> Option<String> {
        self.touch(id);
        let entry = self.cache.get_mut(id)?;
        if entry.generation != generation || !entry.loading {
            return None;
        }
        entry.loading = false;
        match result {
            Ok(()) => {
                entry.complete = true;
                None
            }
            Err(err) => {
                entry.failed = true;
                Some(err)
            }
        }
    }

    pub(crate) fn set_scene_tracks(&mut self, id: &str, tracks: Vec<Track>) {
        let entry = self.entry_mut(id);
        entry.set(tracks);
        entry.loading = false;
        entry.complete = true;
        entry.failed = false;
    }

    pub(crate) fn tracks(&self, id: &str) -> &[Track] {
        self.cache.get(id).map_or(&[], |entry| entry.tracks.as_slice())
    }

    pub(crate) fn keys(&self, id: &str) -> &[String] {
        self.cache.get(id).map_or(&[], |entry| entry.keys.as_slice())
    }

    pub(crate) fn is_loading(&self, id: &str) -> bool {
        self.cache.get(id).is_some_and(|entry| entry.loading)
    }
}

impl State {
    pub(crate) fn refresh_saved_collections(&mut self) {
        if !self.account.signed_in {
            self.collections.clear_saved();
            return;
        }
        self.ensure_saved();
    }

    pub(crate) fn ensure_saved(&mut self) {
        if !self.account.signed_in {
            return;
        }
        let Some(client) = self.client() else { return };
        let Some(generation) = self.collections.begin_saved_refresh(Instant::now()) else { return };
        let handle = self.handle.clone();
        spawn("ytm-saved", move || {
            let result = client.discover().saved_collections().map_err(|err| err.to_string());
            handle.update(move |s, _| {
                if let Some(err) = s.collections.finish_saved_refresh(generation, result, Instant::now()) {
                    s.error = Some(format!("Could not load playlists: {err}"));
                }
            });
        });
    }

    pub(crate) fn saved_visible(&mut self, rows: Range<usize>) {
        let covers: Vec<String> = {
            let saved = &self.collections.saved;
            let range = rows.start.min(saved.len())..rows.end.min(saved.len());
            saved[range].iter().filter_map(|collection| collection.cover.clone()).collect()
        };
        self.fetch_artwork(covers);
    }

    pub(crate) fn open_collection(&mut self, collection: Collection) {
        match collection.kind {
            ytm_core::CollectionKind::Album => {
                self.open_album(&collection.id);
            }
            ytm_core::CollectionKind::Artist => {
                self.open_artist(&collection.id);
            }
            _ => self.navigate(Page::Collection(collection)),
        }
    }

    pub(crate) fn ensure_collection(&mut self, collection: &Collection) {
        if let Some(cover) = &collection.cover {
            self.fetch_artwork(vec![cover.clone()]);
        }
        let Some(client) = self.client() else { return };
        let id = collection.id.clone();
        let Some(generation) = self.collections.begin_collection(&id) else { return };
        let handle = self.handle.clone();
        let coll = collection.clone();
        let play_id = id.clone();
        let page_id = id.clone();
        let page_handle = handle.clone();
        spawn("ytm-collection", move || {
            let result = client
                .discover()
                .tracks(&coll, move |page| {
                    let page = page.to_vec();
                    let handle = page_handle.clone();
                    let id = page_id.clone();
                    handle.update(move |s, _| s.collections.append_page(&id, generation, &page));
                })
                .map_err(|err| err.to_string());
            handle.update(move |s, _| {
                if let Some(err) = s.collections.finish_collection(&play_id, generation, result) {
                    s.error = Some(format!("Could not load {}: {err}", coll.title));
                }
            });
        });
    }

    pub(crate) fn reload_collection(&mut self, collection: &Collection) {
        self.collections.reset_collection(&collection.id);
        self.ensure_collection(collection);
    }

    pub(crate) fn collection_owned(&self, id: &str) -> bool {
        self.collections.scene_owned.contains(id)
            || self.client().and_then(|client| client.discover().playlist_meta(id)).is_some_and(|meta| meta.owned)
    }

    pub(crate) fn play_collection(&mut self, id: &str, index: usize) {
        let Some((tracks, index)) = collection_start(self.collections.tracks(id), index) else { return };
        self.play_tracks(tracks, index, false);
    }

    pub(crate) fn shuffle_collection(&mut self, id: &str) {
        let mut tracks = self.collections.tracks(id).to_vec();
        if tracks.is_empty() {
            return;
        }
        shuffle(&mut tracks);
        self.play_tracks(tracks, 0, false);
    }
}

/// The queue and start index for playing a collection from `index`, in collection order.
pub(crate) fn collection_start(tracks: &[Track], index: usize) -> Option<(Vec<Track>, usize)> {
    (index < tracks.len()).then(|| (tracks.to_vec(), index))
}

fn shuffle(tracks: &mut [Track]) {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0x9E37_79B9_7F4A_7C15, |duration| duration.as_nanos() as u64);
    let mut state = seed ^ (tracks.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for i in (1..tracks.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let j = (state as usize) % (i + 1);
        tracks.swap(i, j);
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
            artist_links: Vec::new(),
            album: None,
            album_id: None,
            duration: Some(180),
            cover: None,
        }
    }

    #[test]
    fn collection_play_keeps_order_and_starts_at_the_clicked_row() {
        let tracks = vec![track("a"), track("b"), track("c")];
        let (queue, start) = collection_start(&tracks, 0).unwrap();
        assert_eq!(queue.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(start, 0);

        let (queue, start) = collection_start(&tracks, 2).unwrap();
        assert_eq!(queue.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["a", "b", "c"]);
        assert_eq!(start, 2);

        assert!(collection_start(&tracks, 3).is_none());
        assert!(collection_start(&[], 0).is_none());
    }

    #[test]
    fn loading_pages_recomputes_unique_keys_for_repeated_tracks() {
        let mut cache = Collections::default();
        let generation = cache.begin_collection("pl").unwrap();
        cache.append_page("pl", generation, &[track("a"), track("a")]);
        cache.append_page("pl", generation, &[track("b"), track("a")]);
        assert_eq!(cache.finish_collection("pl", generation, Ok(())), None);
        let keys = cache.keys("pl");
        assert_eq!(keys, ["a", "a#2", "b", "a#3"]);
        assert_eq!(cache.tracks("pl").len(), 4);
    }

    #[test]
    fn opening_fifty_collections_keeps_only_the_eight_most_recent() {
        let mut cache = Collections::default();
        for i in 0..50 {
            let id = format!("pl-{i}");
            let generation = cache.begin_collection(&id).unwrap();
            cache.append_page(&id, generation, &[track(&id)]);
            assert_eq!(cache.finish_collection(&id, generation, Ok(())), None);
        }
        assert_eq!(cache.cache.len(), MAX_COLLECTIONS);
        assert!(cache.tracks("pl-0").is_empty());
        assert!(cache.tracks("pl-41").is_empty());
        assert_eq!(cache.tracks("pl-42").len(), 1);
        assert_eq!(cache.tracks("pl-49").len(), 1);
    }

    #[test]
    fn shuffling_keeps_every_track_once() {
        let mut tracks = vec![track("a"), track("b"), track("c"), track("d")];
        shuffle(&mut tracks);
        let mut ids: Vec<&str> = tracks.iter().map(|t| t.id.as_str()).collect();
        ids.sort_unstable();
        assert_eq!(ids, ["a", "b", "c", "d"]);
    }
}
