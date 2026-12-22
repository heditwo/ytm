use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ytm_core::{ArtistSummary, Collection, LibraryData, Track};

use super::{State, spawn};

const LIBRARY_MAX_AGE: Duration = Duration::from_secs(10 * 60);
const COVER_BATCH: usize = 120;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LibrarySection {
    #[default]
    Playlists,
    Albums,
    Songs,
    Artists,
    Podcasts,
    Uploads,
}

impl LibrarySection {
    pub(crate) const ALL: [Self; 6] =
        [Self::Playlists, Self::Albums, Self::Songs, Self::Artists, Self::Podcasts, Self::Uploads];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Playlists => "Playlists",
            Self::Albums => "Albums",
            Self::Songs => "Songs",
            Self::Artists => "Artists",
            Self::Podcasts => "Podcasts",
            Self::Uploads => "Uploads",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Playlists => "playlists",
            Self::Albums => "albums",
            Self::Songs => "songs",
            Self::Artists => "artists",
            Self::Podcasts => "podcasts",
            Self::Uploads => "uploads",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum LibrarySort {
    #[default]
    Recent,
    Name,
}

impl LibrarySort {
    pub(crate) const ALL: [Self; 2] = [Self::Recent, Self::Name];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Recent => "Recent",
            Self::Name => "A–Z",
        }
    }

    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Recent => "recent",
            Self::Name => "az",
        }
    }
}

#[derive(Default)]
pub(crate) struct LibraryView {
    pub(crate) playlists: Arc<Vec<Collection>>,
    pub(crate) albums: Arc<Vec<Collection>>,
    pub(crate) songs: Arc<Vec<Track>>,
    pub(crate) artists: Arc<Vec<ArtistSummary>>,
    pub(crate) podcasts: Arc<Vec<Collection>>,
    pub(crate) upload_tracks: Arc<Vec<Track>>,
    pub(crate) upload_albums: Arc<Vec<Collection>>,
}

#[derive(Default)]
pub(crate) struct LibraryPage {
    data: Arc<LibraryData>,
    pub(crate) view: LibraryView,
    pub(crate) section: LibrarySection,
    pub(crate) sort: LibrarySort,
    refreshed_at: Option<Instant>,
    loading: bool,
    generation: u64,
}

impl LibraryPage {
    pub(crate) fn is_loading(&self) -> bool {
        self.loading
    }

    pub(crate) fn has_data(&self) -> bool {
        !self.data.playlists.is_empty()
            || !self.data.albums.is_empty()
            || !self.data.songs.is_empty()
            || !self.data.artists.is_empty()
            || !self.data.podcasts.is_empty()
            || !self.data.upload_tracks.is_empty()
            || !self.data.upload_albums.is_empty()
    }

    fn is_stale(&self, now: Instant) -> bool {
        match self.refreshed_at {
            Some(at) => now.saturating_duration_since(at) > LIBRARY_MAX_AGE,
            None => true,
        }
    }

    fn rebuild_view(&mut self) {
        let data = &self.data;
        let sort = self.sort;
        self.view = LibraryView {
            playlists: Arc::new(sorted_collections(&data.playlists, sort)),
            albums: Arc::new(sorted_collections(&data.albums, sort)),
            songs: Arc::new(sorted_tracks(&data.songs, sort)),
            artists: Arc::new(sorted_artists(&data.artists, sort)),
            podcasts: Arc::new(sorted_collections(&data.podcasts, sort)),
            upload_tracks: Arc::new(sorted_tracks(&data.upload_tracks, sort)),
            upload_albums: Arc::new(sorted_collections(&data.upload_albums, sort)),
        };
    }

    pub(crate) fn set_cached(&mut self, data: LibraryData) {
        self.data = Arc::new(data);
        self.rebuild_view();
    }

    pub(crate) fn set_scene(&mut self, data: LibraryData) {
        self.data = Arc::new(data);
        self.sort = LibrarySort::Recent;
        self.rebuild_view();
        self.refreshed_at = Some(Instant::now());
        self.loading = false;
    }

    fn set_data(&mut self, data: LibraryData, now: Instant) {
        self.data = Arc::new(data);
        self.rebuild_view();
        self.refreshed_at = Some(now);
    }

    fn begin_refresh(&mut self, now: Instant) -> Option<u64> {
        if self.loading || !self.is_stale(now) {
            return None;
        }
        self.loading = true;
        self.generation = self.generation.wrapping_add(1);
        Some(self.generation)
    }

    fn finish_refresh(&mut self, generation: u64, result: Result<LibraryData, String>, now: Instant) -> Option<String> {
        if self.generation != generation || !self.loading {
            return None;
        }
        self.loading = false;
        match result {
            Ok(data) => {
                self.set_data(data, now);
                None
            }
            Err(err) => Some(err),
        }
    }

    pub(crate) fn set_sort(&mut self, sort: LibrarySort) {
        if self.sort == sort {
            return;
        }
        self.sort = sort;
        self.rebuild_view();
    }

    pub(crate) fn clear(&mut self) {
        self.data = Arc::default();
        self.view = LibraryView::default();
        self.refreshed_at = None;
        self.loading = false;
        self.generation = self.generation.wrapping_add(1);
    }
}

impl State {
    pub(crate) fn set_scene_library(&mut self, data: LibraryData) {
        self.library_page.set_scene(data);
    }

    /// Shows the cached Library at once and refreshes it in the background when stale.
    pub(crate) fn ensure_user_library(&mut self) {
        if !self.account.signed_in {
            return;
        }
        let Some(client) = self.client() else { return };
        let Some(generation) = self.library_page.begin_refresh(Instant::now()) else { return };
        let handle = self.handle.clone();
        spawn("ytm-user-library", move || {
            let result = client.user_library().library().map_err(|err| err.to_string());
            handle.update(move |s, _| {
                if let Some(err) = s.finish_library_page(generation, result, Instant::now()) {
                    s.error = Some(format!("Could not load your library: {err}"));
                } else {
                    s.fetch_library_covers();
                }
            });
        });
    }

    fn finish_library_page(
        &mut self,
        generation: u64,
        result: Result<LibraryData, String>,
        now: Instant,
    ) -> Option<String> {
        self.library_page.finish_refresh(generation, result, now)
    }

    pub(crate) fn set_library_section(&mut self, section: LibrarySection) {
        if self.library_page.section == section {
            return;
        }
        self.library_page.section = section;
        self.fetch_library_covers();
    }

    pub(crate) fn set_library_sort(&mut self, sort: LibrarySort) {
        if self.library_page.sort == sort {
            return;
        }
        self.library_page.set_sort(sort);
        self.fetch_library_covers();
    }

    pub(crate) fn fetch_library_covers(&mut self) {
        let covers = match self.library_page.section {
            LibrarySection::Playlists => collection_covers(&self.library_page.view.playlists),
            LibrarySection::Albums => collection_covers(&self.library_page.view.albums),
            LibrarySection::Artists => artist_covers(&self.library_page.view.artists),
            LibrarySection::Podcasts => collection_covers(&self.library_page.view.podcasts),
            LibrarySection::Songs => track_covers(&self.library_page.view.songs, 0..30),
            LibrarySection::Uploads => {
                let mut covers = collection_covers(&self.library_page.view.upload_albums);
                covers.extend(track_covers(&self.library_page.view.upload_tracks, 0..30));
                covers.truncate(COVER_BATCH);
                covers
            }
        };
        self.fetch_artwork(covers);
    }

    pub(crate) fn library_rows_visible(&mut self, rows: Range<usize>) {
        let covers = match self.library_page.section {
            LibrarySection::Songs => track_covers(&self.library_page.view.songs, rows),
            LibrarySection::Uploads => track_covers(&self.library_page.view.upload_tracks, rows),
            _ => Vec::new(),
        };
        self.fetch_artwork(covers);
    }

    pub(crate) fn play_library_songs(&mut self, index: usize) {
        let tracks = self.library_page.view.songs.as_ref().clone();
        if index < tracks.len() {
            self.play_tracks(tracks, index, false);
        }
    }

    pub(crate) fn play_library_uploads(&mut self, index: usize) {
        let tracks = self.library_page.view.upload_tracks.as_ref().clone();
        if index < tracks.len() {
            self.play_tracks(tracks, index, false);
        }
    }
}

fn sorted_collections(items: &[Collection], sort: LibrarySort) -> Vec<Collection> {
    let mut copy = items.to_vec();
    if sort == LibrarySort::Name {
        copy.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()).then_with(|| a.title.cmp(&b.title)));
    }
    copy
}

fn sorted_tracks(items: &[Track], sort: LibrarySort) -> Vec<Track> {
    let mut copy = items.to_vec();
    if sort == LibrarySort::Name {
        copy.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()).then_with(|| a.title.cmp(&b.title)));
    }
    copy
}

fn sorted_artists(items: &[ArtistSummary], sort: LibrarySort) -> Vec<ArtistSummary> {
    let mut copy = items.to_vec();
    if sort == LibrarySort::Name {
        copy.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.name.cmp(&b.name)));
    }
    copy
}

fn collection_covers(items: &[Collection]) -> Vec<String> {
    items.iter().take(COVER_BATCH).filter_map(|collection| collection.cover.clone()).collect()
}

fn artist_covers(items: &[ArtistSummary]) -> Vec<String> {
    items.iter().take(COVER_BATCH).filter_map(|artist| artist.cover.clone()).collect()
}

fn track_covers(tracks: &[Track], rows: Range<usize>) -> Vec<String> {
    let rows = rows.start.min(tracks.len())..rows.end.min(tracks.len());
    tracks[rows].iter().filter_map(|track| track.cover.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ytm_core::CollectionKind;

    fn collection(id: &str, title: &str) -> Collection {
        Collection {
            id: id.into(),
            kind: CollectionKind::Playlist,
            title: title.into(),
            subtitle: String::new(),
            cover: None,
        }
    }

    fn track(id: &str, title: &str) -> Track {
        Track {
            id: id.into(),
            title: title.into(),
            artists: "Artist".into(),
            artist_links: Vec::new(),
            album: None,
            album_id: None,
            duration: Some(180),
            cover: None,
        }
    }

    fn artist(id: &str, name: &str) -> ArtistSummary {
        ArtistSummary { id: id.into(), name: name.into(), cover: None, subscribers: None }
    }

    fn sample() -> LibraryData {
        LibraryData {
            playlists: vec![collection("p2", "beta"), collection("p1", "Alpha")],
            albums: vec![collection("a1", "Album")],
            songs: vec![track("t2", "zebra"), track("t1", "Apple")],
            artists: vec![artist("u2", "zed"), artist("u1", "Adele")],
            podcasts: Vec::new(),
            upload_tracks: vec![track("up2", "Two"), track("up1", "One")],
            upload_albums: Vec::new(),
        }
    }

    #[test]
    fn default_sort_keeps_youtube_order_and_name_sort_is_alphabetical() {
        let mut page = LibraryPage::default();
        page.set_cached(sample());
        assert_eq!(page.sort, LibrarySort::Recent);
        assert_eq!(page.view.playlists.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["p2", "p1"]);
        assert_eq!(page.view.songs.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t2", "t1"]);

        page.set_sort(LibrarySort::Name);
        assert_eq!(page.view.playlists.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["p1", "p2"]);
        assert_eq!(page.view.songs.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["t1", "t2"]);
        assert_eq!(page.view.artists.iter().map(|a| a.id.as_str()).collect::<Vec<_>>(), ["u1", "u2"]);

        page.set_sort(LibrarySort::Recent);
        assert_eq!(page.view.playlists.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["p2", "p1"]);
    }

    #[test]
    fn stale_refresh_results_are_ignored() {
        let mut page = LibraryPage::default();
        let now = Instant::now();
        let old = page.begin_refresh(now).unwrap();
        assert!(page.begin_refresh(now).is_none(), "one refresh at a time");
        page.clear();
        let fresh = page.begin_refresh(now).unwrap();
        assert_ne!(old, fresh);
        assert_eq!(page.finish_refresh(old, Ok(sample()), now), None);
        assert!(!page.has_data());
        assert_eq!(page.finish_refresh(fresh, Ok(sample()), now), None);
        assert!(page.has_data());
        assert!(!page.is_stale(now));
        assert!(page.begin_refresh(now).is_none(), "fresh data does not refresh again");
        assert!(page.begin_refresh(now + LIBRARY_MAX_AGE + Duration::from_secs(1)).is_some());
        assert_eq!(page.finish_refresh(fresh, Err("offline".into()), now), None, "stale generation");
    }

    #[test]
    fn scene_data_marks_the_page_fresh() {
        let mut page = LibraryPage::default();
        page.set_scene(sample());
        let now = Instant::now();
        assert!(!page.is_stale(now));
        assert!(!page.is_loading());
        assert!(page.has_data());
        assert_eq!(page.view.artists.len(), 2);
        assert_eq!(page.view.upload_tracks.len(), 2);
        assert_eq!(page.sort, LibrarySort::Recent);
    }

    #[test]
    fn clear_resets_the_page_and_increments_generation() {
        let mut page = LibraryPage::default();
        page.set_scene(sample());
        let generation = page.generation;
        page.clear();
        assert!(!page.has_data());
        assert_eq!(page.generation, generation.wrapping_add(1));
        assert!(page.view.playlists.is_empty());
    }
}
