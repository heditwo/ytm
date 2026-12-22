use std::collections::HashMap;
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

/// Cached artist and album pages, loaded on demand.
#[derive(Default)]
pub(crate) struct ArtistState {
    artists: HashMap<String, ArtistEntry>,
    albums: HashMap<String, AlbumEntry>,
}

impl ArtistState {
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
        self.artists.insert(page.id.clone(), ArtistEntry { page: Some(Arc::new(page)), loading: false, failed: false });
    }

    pub(crate) fn set_scene_album(&mut self, page: AlbumPage) {
        self.albums.insert(page.id.clone(), AlbumEntry { page: Some(Arc::new(page)), loading: false, failed: false });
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
        let entry = self.artist.artists.entry(id.to_owned()).or_default();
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
                self.artist
                    .artists
                    .insert(id.to_owned(), ArtistEntry { page: Some(Arc::new(page)), loading: false, failed: false });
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
        let entry = self.artist.albums.entry(id.to_owned()).or_default();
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
                    .albums
                    .insert(id.to_owned(), AlbumEntry { page: Some(Arc::new(page)), loading: false, failed: false });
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
