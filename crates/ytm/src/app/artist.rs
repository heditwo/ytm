use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ytm_core::{AlbumPage, ArtistPage, Track};

use super::{Page, State, spawn};

#[derive(Default)]
struct ArtistEntry {
    page: Option<Arc<ArtistPage>>,
    loading: bool,
    failed: bool,
}

#[derive(Default)]
struct AlbumEntry {
    page: Option<Arc<AlbumPage>>,
    loading: bool,
    failed: bool,
}

const MAX_ARTIST_PAGES: usize = 32;
const MAX_ALBUM_PAGES: usize = 32;

/// Cached artist and album pages, loaded on demand.
#[derive(Default)]
pub(crate) struct ArtistState {
    artists: HashMap<String, ArtistEntry>,
    artist_order: VecDeque<String>,
    albums: HashMap<String, AlbumEntry>,
    album_order: VecDeque<String>,
}

impl ArtistState {
    fn touch_artist(&mut self, id: &str) {
        if !self.artists.contains_key(id) {
            return;
        }
        self.artist_order.retain(|existing| existing != id);
        self.artist_order.push_back(id.to_owned());
    }

    fn evict_artists_for(&mut self, incoming: &str) {
        while self.artists.len() >= MAX_ARTIST_PAGES && !self.artists.contains_key(incoming) {
            if self.artist_order.is_empty() {
                self.artist_order.extend(self.artists.keys().cloned());
            }
            let victim = self
                .artist_order
                .iter()
                .position(|id| self.artists.get(id).is_some_and(|entry| !entry.loading))
                .or_else(|| self.artist_order.iter().position(|id| self.artists.contains_key(id)))
                .and_then(|index| self.artist_order.remove(index));
            let Some(victim) = victim else { break };
            self.artists.remove(&victim);
        }
    }

    fn put_artist(&mut self, id: String, entry: ArtistEntry) {
        self.evict_artists_for(&id);
        self.artists.insert(id.clone(), entry);
        self.touch_artist(&id);
    }

    fn touch_album(&mut self, id: &str) {
        if !self.albums.contains_key(id) {
            return;
        }
        self.album_order.retain(|existing| existing != id);
        self.album_order.push_back(id.to_owned());
    }

    fn evict_albums_for(&mut self, incoming: &str) {
        while self.albums.len() >= MAX_ALBUM_PAGES && !self.albums.contains_key(incoming) {
            if self.album_order.is_empty() {
                self.album_order.extend(self.albums.keys().cloned());
            }
            let victim = self
                .album_order
                .iter()
                .position(|id| self.albums.get(id).is_some_and(|entry| !entry.loading))
                .or_else(|| self.album_order.iter().position(|id| self.albums.contains_key(id)))
                .and_then(|index| self.album_order.remove(index));
            let Some(victim) = victim else { break };
            self.albums.remove(&victim);
        }
    }

    fn put_album(&mut self, id: String, entry: AlbumEntry) {
        self.evict_albums_for(&id);
        self.albums.insert(id.clone(), entry);
        self.touch_album(&id);
    }

    pub(crate) fn artist(&self, id: &str) -> Option<&ArtistPage> {
        self.artists.get(id).and_then(|entry| entry.page.as_deref())
    }

    pub(crate) fn artist_failed(&self, id: &str) -> bool {
        self.artists.get(id).is_some_and(|entry| entry.failed)
    }

    pub(crate) fn album(&self, id: &str) -> Option<&AlbumPage> {
        self.albums.get(id).and_then(|entry| entry.page.as_deref())
    }

    pub(crate) fn album_failed(&self, id: &str) -> bool {
        self.albums.get(id).is_some_and(|entry| entry.failed)
    }

    pub(crate) fn set_scene_artist(&mut self, page: ArtistPage) {
        let id = page.id.clone();
        self.put_artist(id, ArtistEntry { page: Some(Arc::new(page)), loading: false, failed: false });
    }

    pub(crate) fn set_scene_album(&mut self, page: AlbumPage) {
        let id = page.id.clone();
        self.put_album(id, AlbumEntry { page: Some(Arc::new(page)), loading: false, failed: false });
    }
}

impl State {
    pub(crate) fn open_artist(&mut self, id: &str) -> bool {
        let id = id.trim();
        if id.is_empty() {
            return false;
        }
        self.navigate(Page::Artist(id.to_owned()));
        true
    }

    pub(crate) fn open_album(&mut self, id: &str) -> bool {
        let id = id.trim();
        if id.is_empty() {
            return false;
        }
        self.navigate(Page::Album(id.to_owned()));
        true
    }

    pub(crate) fn ensure_artist(&mut self, id: &str) {
        let Some(client) = self.client() else { return };
        self.artist.evict_artists_for(id);
        if !self.artist.artists.contains_key(id) {
            self.artist.artists.insert(id.to_owned(), ArtistEntry::default());
        }
        self.artist.touch_artist(id);
        let entry = self.artist.artists.get_mut(id).expect("artist entry was just inserted");
        if entry.loading || entry.page.is_some() {
            return;
        }
        entry.loading = true;
        entry.failed = false;
        let artist_id = id.to_owned();
        let handle = self.handle.clone();
        spawn("ytm-artist", move || {
            let result = client.catalog().artist(&artist_id).map_err(|err| err.to_string());
            handle.update(move |s, _| s.finish_artist(&artist_id, result));
        });
    }

    fn finish_artist(&mut self, id: &str, result: Result<ArtistPage, String>) {
        let covers = match result {
            Ok(page) => {
                let covers = artist_covers(&page);
                self.artist.put_artist(
                    id.to_owned(),
                    ArtistEntry { page: Some(Arc::new(page)), loading: false, failed: false },
                );
                covers
            }
            Err(err) => {
                if let Some(entry) = self.artist.artists.get_mut(id) {
                    entry.loading = false;
                    entry.failed = true;
                }
                self.error = Some(format!("Could not load artist: {err}"));
                return;
            }
        };
        self.fetch_artwork(covers);
    }

    pub(crate) fn ensure_album(&mut self, id: &str) {
        let Some(client) = self.client() else { return };
        self.artist.evict_albums_for(id);
        if !self.artist.albums.contains_key(id) {
            self.artist.albums.insert(id.to_owned(), AlbumEntry::default());
        }
        self.artist.touch_album(id);
        let entry = self.artist.albums.get_mut(id).expect("album entry was just inserted");
        if entry.loading || entry.page.is_some() {
            return;
        }
        entry.loading = true;
        entry.failed = false;
        let album_id = id.to_owned();
        let handle = self.handle.clone();
        spawn("ytm-album", move || {
            let result = client.catalog().album(&album_id).map_err(|err| err.to_string());
            handle.update(move |s, _| s.finish_album(&album_id, result));
        });
    }

    fn finish_album(&mut self, id: &str, result: Result<AlbumPage, String>) {
        let covers = match result {
            Ok(page) => {
                let covers = album_covers(&page);
                self.artist
                    .put_album(id.to_owned(), AlbumEntry { page: Some(Arc::new(page)), loading: false, failed: false });
                covers
            }
            Err(err) => {
                if let Some(entry) = self.artist.albums.get_mut(id) {
                    entry.loading = false;
                    entry.failed = true;
                }
                self.error = Some(format!("Could not load album: {err}"));
                return;
            }
        };
        self.fetch_artwork(covers);
    }

    pub(crate) fn play_artist_top(&mut self, id: &str, index: usize) {
        let Some(tracks) = self.artist.artist(id).map(|page| page.tracks.clone()) else { return };
        if index < tracks.len() {
            self.play_tracks(tracks, index, false);
        }
    }

    pub(crate) fn shuffle_artist_top(&mut self, id: &str) {
        let Some(mut tracks) = self.artist.artist(id).map(|page| page.tracks.clone()) else { return };
        if tracks.is_empty() {
            return;
        }
        shuffle(&mut tracks);
        self.play_tracks(tracks, 0, false);
    }

    pub(crate) fn play_album(&mut self, id: &str, index: usize) {
        let Some(tracks) = self.artist.album(id).map(|page| page.tracks.clone()) else { return };
        if index < tracks.len() {
            self.play_tracks(tracks, index, false);
        }
    }

    pub(crate) fn shuffle_album(&mut self, id: &str) {
        let Some(mut tracks) = self.artist.album(id).map(|page| page.tracks.clone()) else { return };
        if tracks.is_empty() {
            return;
        }
        shuffle(&mut tracks);
        self.play_tracks(tracks, 0, false);
    }

    pub(crate) fn album_rows_visible(&mut self, id: &str, rows: Range<usize>) {
        let Some(page) = self.artist.album(id) else { return };
        let covers = slice_covers(&page.tracks, rows);
        self.fetch_artwork(covers);
    }
}

fn artist_covers(page: &ArtistPage) -> Vec<String> {
    let mut covers = Vec::new();
    covers.extend(page.cover.clone());
    covers.extend(page.tracks.iter().take(10).filter_map(|track| track.cover.clone()));
    covers.extend(page.albums.iter().take(18).filter_map(|album| album.cover.clone()));
    covers.extend(page.singles.iter().take(18).filter_map(|album| album.cover.clone()));
    covers.extend(page.videos.iter().take(12).filter_map(|track| track.cover.clone()));
    covers.extend(page.featured.iter().take(12).filter_map(|playlist| playlist.cover.clone()));
    covers.extend(page.similar.iter().take(18).filter_map(|artist| artist.cover.clone()));
    covers
}

fn album_covers(page: &AlbumPage) -> Vec<String> {
    let mut covers = Vec::new();
    covers.extend(page.cover.clone());
    covers.extend(page.tracks.iter().take(40).filter_map(|track| track.cover.clone()));
    covers
}

fn slice_covers(tracks: &[Track], rows: Range<usize>) -> Vec<String> {
    let rows = rows.start.min(tracks.len())..rows.end.min(tracks.len());
    tracks[rows].iter().filter_map(|track| track.cover.clone()).collect()
}

fn shuffle<T>(items: &mut [T]) {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0x9E37_79B9_7F4A_7C15, |duration| duration.as_nanos() as u64);
    let mut state = seed ^ (items.len() as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    for i in (1..items.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let j = (state as usize) % (i + 1);
        items.swap(i, j);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artist_and_album_caches_are_bounded() {
        let mut state = ArtistState::default();
        for i in 0..100 {
            state.put_artist(format!("artist-{i}"), ArtistEntry::default());
            state.put_album(format!("album-{i}"), AlbumEntry::default());
        }
        assert_eq!(state.artists.len(), MAX_ARTIST_PAGES);
        assert_eq!(state.albums.len(), MAX_ALBUM_PAGES);
        assert!(state.artist("artist-0").is_none());
        assert!(state.album("album-0").is_none());
        assert!(state.artists.contains_key("artist-99"));
        assert!(state.albums.contains_key("album-99"));
    }
}
