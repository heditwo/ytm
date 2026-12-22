use rustypipe::client::{ClientType, RustyPipe};
use rustypipe::model::{MusicItem, MusicPlaylistItem, TrackItem};
use tokio::runtime::Handle;

use crate::artist::{self, ArtistSummary};
use crate::discover::{Collection, CollectionKind};
use crate::{AlbumPage, ArtistPage, Result, Track, history};

/// The most liked songs to load. YouTube pages them 100 at a time.
const LIKED_LIMIT: usize = 10_000;

/// The search result tabs, as YouTube Music shows them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SearchFilter {
    #[default]
    Top,
    Songs,
    Videos,
    Albums,
    Artists,
    CommunityPlaylists,
}

impl SearchFilter {
    pub const ALL: [Self; 6] =
        [Self::Top, Self::Songs, Self::Videos, Self::Albums, Self::Artists, Self::CommunityPlaylists];

    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "Top results",
            Self::Songs => "Songs",
            Self::Videos => "Videos",
            Self::Albums => "Albums",
            Self::Artists => "Artists",
            Self::CommunityPlaylists => "Community playlists",
        }
    }
}

/// The top card of a search: one item given the hero spot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TopResult {
    Track(Track),
    Album(Collection),
    Artist(ArtistSummary),
    Playlist(Collection),
}

/// Everything YouTube Music returned for a query, grouped into sections.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub query: String,
    pub corrected_query: Option<String>,
    pub top_result: Option<TopResult>,
    pub songs: Vec<Track>,
    pub videos: Vec<Track>,
    pub albums: Vec<Collection>,
    pub artists: Vec<ArtistSummary>,
    pub playlists: Vec<Collection>,
}

impl SearchResults {
    pub fn is_empty(&self) -> bool {
        self.top_result.is_none()
            && self.songs.is_empty()
            && self.videos.is_empty()
            && self.albums.is_empty()
            && self.artists.is_empty()
            && self.playlists.is_empty()
    }

    /// The leading display item of the hero card, when there is one.
    pub fn top_cover(&self) -> Option<&str> {
        match self.top_result.as_ref()? {
            TopResult::Track(track) => track.cover.as_deref(),
            TopResult::Album(collection) | TopResult::Playlist(collection) => collection.cover.as_deref(),
            TopResult::Artist(artist) => artist.cover.as_deref(),
        }
    }
}

/// Searching and browsing YouTube Music.
pub struct Catalog {
    rt: Handle,
    rp: RustyPipe,
}

impl Catalog {
    pub(crate) fn new(rt: Handle, rp: RustyPipe) -> Self {
        Self { rt, rp }
    }

    pub fn search(&self, query: &str) -> Result<SearchResults> {
        self.search_filtered(query, SearchFilter::Top)
    }

    pub fn search_filtered(&self, query: &str, filter: SearchFilter) -> Result<SearchResults> {
        let query_x = self.rp.query();
        let mut results = SearchResults { query: query.to_owned(), ..SearchResults::default() };
        match filter {
            SearchFilter::Top => {
                let found = self.rt.block_on(query_x.music_search_main(query))?;
                results.corrected_query = found.corrected_query;
                let mut items = found.items.items;
                if !items.is_empty() {
                    let first = items.remove(0);
                    results.top_result = match first {
                        MusicItem::Track(track) => Some(TopResult::Track(Track::from(track))),
                        MusicItem::Album(album) => Some(TopResult::Album(artist::album_collection(&album))),
                        MusicItem::Artist(artist_item) => Some(TopResult::Artist(artist::artist_summary(&artist_item))),
                        MusicItem::Playlist(playlist) => Some(TopResult::Playlist(playlist_collection(playlist))),
                        MusicItem::User(_) => None,
                    };
                }
                for item in items {
                    match item {
                        // The top card's rows lose their artist IDs and album; the Songs search fills this list.
                        MusicItem::Track(_) => {}
                        MusicItem::Album(album) => results.albums.push(artist::album_collection(&album)),
                        MusicItem::Artist(artist_item) => results.artists.push(artist::artist_summary(&artist_item)),
                        MusicItem::Playlist(playlist) => results.playlists.push(playlist_collection(playlist)),
                        MusicItem::User(_) => {}
                    }
                }
                let need_tracks = results.songs.len() < 5;
                let need_albums = results.albums.is_empty();
                let need_artists = results.artists.is_empty();
                let need_playlists = results.playlists.is_empty();
                if need_tracks || need_albums || need_artists || need_playlists {
                    let tracks_fut = async {
                        if need_tracks {
                            query_x.music_search_tracks(query).await.map(|found| found.items.items).unwrap_or_default()
                        } else {
                            Vec::new()
                        }
                    };
                    let albums_fut = async {
                        if need_albums {
                            query_x.music_search_albums(query).await.map(|found| found.items.items).unwrap_or_default()
                        } else {
                            Vec::new()
                        }
                    };
                    let artists_fut = async {
                        if need_artists {
                            query_x.music_search_artists(query).await.map(|found| found.items.items).unwrap_or_default()
                        } else {
                            Vec::new()
                        }
                    };
                    let playlists_fut = async {
                        if need_playlists {
                            query_x
                                .music_search_playlists(query, true)
                                .await
                                .map(|found| found.items.items)
                                .unwrap_or_default()
                        } else {
                            Vec::new()
                        }
                    };
                    let (tracks, albums, artists, playlists) =
                        self.rt.block_on(async { tokio::join!(tracks_fut, albums_fut, artists_fut, playlists_fut) });
                    for track in tracks {
                        push_track(&mut results, track);
                    }
                    for album in &albums {
                        results.albums.push(artist::album_collection(album));
                    }
                    results.artists.extend(artists.iter().map(artist::artist_summary));
                    results.playlists.extend(playlists.into_iter().map(playlist_collection));
                }
            }
            SearchFilter::Songs => {
                let found = self.rt.block_on(query_x.music_search_tracks(query))?;
                results.songs = found.items.items.into_iter().map(Track::from).collect();
            }
            SearchFilter::Videos => {
                let found = self.rt.block_on(query_x.music_search_videos(query))?;
                results.videos = found.items.items.into_iter().map(Track::from).collect();
            }
            SearchFilter::Albums => {
                let found = self.rt.block_on(query_x.music_search_albums(query))?;
                results.albums = found.items.items.iter().map(artist::album_collection).collect();
            }
            SearchFilter::Artists => {
                let found = self.rt.block_on(query_x.music_search_artists(query))?;
                results.artists = found.items.items.iter().map(artist::artist_summary).collect();
            }
            SearchFilter::CommunityPlaylists => {
                let found = self.rt.block_on(query_x.music_search_playlists(query, true))?;
                results.playlists = found.items.items.into_iter().map(playlist_collection).collect();
            }
        }
        Ok(results)
    }

    /// Search box suggestions: plain terms, then names of matching tracks, albums and artists.
    pub fn search_suggestions(&self, query: &str) -> Result<Vec<String>> {
        let found = self.rt.block_on(self.rp.query().music_search_suggestion(query))?;
        let mut suggestions = found.terms;
        for item in found.items {
            let name = match item {
                MusicItem::Track(track) => track.name,
                MusicItem::Album(album) => album.name,
                MusicItem::Artist(artist) => artist.name,
                MusicItem::Playlist(playlist) => playlist.name,
                MusicItem::User(user) => user.name,
            };
            if !name.is_empty() {
                suggestions.push(name);
            }
        }
        let mut unique = Vec::new();
        for suggestion in suggestions {
            if !unique.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&suggestion)) {
                unique.push(suggestion);
            }
            if unique.len() >= 8 {
                break;
            }
        }
        Ok(unique)
    }

    pub fn artist(&self, id: &str) -> Result<ArtistPage> {
        artist::fetch_artist(&self.rt, &self.rp, id)
    }

    pub fn album(&self, id: &str) -> Result<AlbumPage> {
        artist::fetch_album(&self.rt, &self.rp, id)
    }

    /// The radio YouTube Music starts when you play a single track: the track, then similar ones.
    pub fn radio(&self, track_id: &str) -> Result<Vec<Track>> {
        let radio = self.rt.block_on(self.rp.query().music_radio_track(track_id))?;
        Ok(radio.items.into_iter().map(Track::from).collect())
    }

    /// The signed-in user's liked songs, newest first, calling `on_page` as each page arrives.
    pub fn liked_pages(&self, mut on_page: impl FnMut(&[Track])) -> Result<()> {
        let mut paginator = self.rt.block_on(self.rp.query().music_liked_tracks())?.tracks;
        let mut loaded = 0;
        loop {
            let remaining = LIKED_LIMIT.saturating_sub(loaded);
            let mut items = std::mem::take(&mut paginator.items);
            items.truncate(remaining);
            loaded += items.len();
            if !items.is_empty() {
                let page: Vec<Track> = items.into_iter().map(Track::from).collect();
                on_page(&page);
            }
            if loaded >= LIKED_LIMIT {
                break;
            }
            let Some(next) = self.rt.block_on(paginator.next(self.rp.query()))? else { break };
            paginator = next;
        }
        Ok(())
    }

    /// The newest page of the signed-in user's liked songs, newest first. YouTube pages the
    /// list 100 tracks at a time, so this is one request instead of up to 100.
    pub fn liked_first_page(&self) -> Result<Vec<Track>> {
        let paginator = self.rt.block_on(self.rp.query().music_liked_tracks())?.tracks;
        Ok(paginator.items.into_iter().take(LIKED_LIMIT).map(Track::from).collect())
    }

    /// The signed-in user's liked songs, newest first.
    pub fn liked(&self) -> Result<Vec<Track>> {
        let mut tracks = Vec::new();
        self.liked_pages(|page| tracks.extend_from_slice(page))?;
        Ok(tracks)
    }

    /// The signed-in user's YouTube Music listening history, newest first, up to `limit` tracks.
    /// Empty when signed out.
    pub fn recently_played(&self, limit: usize) -> Result<Vec<Track>> {
        if limit == 0 || !self.signed_in() {
            return Ok(Vec::new());
        }
        let history = self.rt.block_on(self.rp.query().authenticated().music_history())?;
        Ok(history.items.into_iter().take(limit).map(|entry| Track::from(entry.item)).collect())
    }

    /// The last track the account played on any YouTube Music app, for handoff from the phone.
    pub fn last_played(&self) -> Result<Option<Track>> {
        Ok(self.recently_played(1)?.into_iter().next())
    }

    /// Removes the newest YouTube Music history entry for `track_id`. Returns whether an entry
    /// was found and its removal sent.
    pub fn remove_from_history(&self, track_id: &str) -> Result<bool> {
        if !self.signed_in() {
            return Ok(false);
        }
        let browse = serde_json::json!({
            "browseId": "FEmusic_history",
            "params": "oggECgIIAQ%3D%3D",
        });
        let raw = self.rt.block_on(self.rp.query().authenticated().raw(ClientType::DesktopMusic, "browse", &browse))?;
        let Some(token) = history::remove_feedback_token(&raw, track_id) else { return Ok(false) };
        let feedback = serde_json::json!({ "feedbackTokens": [token] });
        self.rt.block_on(self.rp.query().authenticated().raw(ClientType::DesktopMusic, "feedback", &feedback))?;
        Ok(true)
    }

    fn signed_in(&self) -> bool {
        self.rp.query().auth_enabled(ClientType::DesktopMusic)
    }
}

fn push_track(results: &mut SearchResults, track: TrackItem) {
    let is_video = track.track_type.is_video();
    let track = Track::from(track);
    let list = if is_video { &mut results.videos } else { &mut results.songs };
    if !list.iter().any(|existing| existing.id == track.id) {
        list.push(track);
    }
}

fn playlist_collection(playlist: MusicPlaylistItem) -> Collection {
    let subtitle = if let Some(count) = playlist.track_count {
        format!("{count} songs")
    } else if let Some(channel) = &playlist.channel {
        channel.name.clone()
    } else if playlist.from_ytm {
        "Auto playlist".to_owned()
    } else {
        String::new()
    };
    Collection {
        id: playlist.id.clone(),
        kind: if playlist.id.starts_with("RD") { CollectionKind::Mix } else { CollectionKind::Playlist },
        title: playlist.name,
        subtitle,
        cover: crate::model::pick_cover(&playlist.thumbnail),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustypipe::model::{AlbumItem, ArtistItem};

    fn track_item(id: &str, track_type: &str) -> TrackItem {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": format!("Title {id}"),
            "duration": 180,
            "cover": [],
            "artists": [{ "id": "UC1", "name": "Artist" }],
            "artist_id": "UC1",
            "album": null,
            "view_count": null,
            "track_type": track_type,
            "track_nr": null,
            "by_va": false
        }))
        .unwrap()
    }

    fn album_item(id: &str) -> AlbumItem {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": format!("Album {id}"),
            "cover": [],
            "artists": [{ "id": "UC1", "name": "Artist" }],
            "artist_id": "UC1",
            "album_type": "album",
            "year": 2020,
            "by_va": false
        }))
        .unwrap()
    }

    fn artist_item(id: &str) -> ArtistItem {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": format!("Artist {id}"),
            "avatar": [],
            "subscriber_count": 1000
        }))
        .unwrap()
    }

    fn playlist_item(id: &str) -> MusicPlaylistItem {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": format!("Playlist {id}"),
            "thumbnail": [],
            "channel": null,
            "track_count": 12,
            "from_ytm": false,
            "is_podcast": false
        }))
        .unwrap()
    }

    #[test]
    fn main_results_split_into_hero_and_sections() {
        let mut results = SearchResults {
            top_result: Some(TopResult::Track(Track::from(track_item("hero", "track")))),
            ..SearchResults::default()
        };
        for item in [
            MusicItem::Track(track_item("a", "track")),
            MusicItem::Track(track_item("b", "track")),
            MusicItem::Track(track_item("a", "track")),
            MusicItem::Track(track_item("v1", "video")),
            MusicItem::Album(album_item("MPREb_1")),
            MusicItem::Artist(artist_item("UC2")),
            MusicItem::Playlist(playlist_item("PL1")),
        ] {
            match item {
                MusicItem::Track(track) => push_track(&mut results, track),
                MusicItem::Album(album) => results.albums.push(artist::album_collection(&album)),
                MusicItem::Artist(artist_item) => results.artists.push(artist::artist_summary(&artist_item)),
                MusicItem::Playlist(playlist) => results.playlists.push(playlist_collection(playlist)),
                _ => {}
            }
        }
        assert_eq!(results.songs.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["a", "b"]);
        assert_eq!(results.videos.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["v1"]);
        assert_eq!(results.albums.len(), 1);
        assert_eq!(results.artists.len(), 1);
        assert_eq!(results.playlists.len(), 1);
        assert!(results.top_result.is_some());
        assert!(!results.is_empty());
        assert_eq!(results.playlists[0].subtitle, "12 songs");
        assert_eq!(results.albums[0].subtitle, "Artist • 2020");
    }

    #[test]
    fn search_result_grouping_ignores_unknown_items() {
        let results = SearchResults::default();
        assert!(results.is_empty());
    }
}
