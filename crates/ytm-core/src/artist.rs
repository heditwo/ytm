//! Artist pages and album details.

use rustypipe::client::RustyPipe;
use rustypipe::model::{AlbumItem, AlbumType, ArtistId, ArtistItem, MusicArtist, MusicPlaylistItem};

use crate::discover::{Collection, CollectionKind};
use crate::model::{pick_cover, pick_cover_sized};
use crate::{ArtistLink, Result, Track};

const ARTIST_HEADER_PX: u32 = 320;
const VIDEO_LIMIT: usize = 12;

/// An artist card shown in search results and on other artist pages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtistSummary {
    pub id: String,
    pub name: String,
    pub cover: Option<String>,
    pub subscribers: Option<u64>,
}

/// A full artist page: header, top songs and shelves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtistPage {
    pub id: String,
    pub name: String,
    pub cover: Option<String>,
    pub subscribers: Option<u64>,
    pub description: Option<String>,
    pub tracks: Vec<Track>,
    pub albums: Vec<Collection>,
    pub singles: Vec<Collection>,
    pub videos: Vec<Track>,
    pub featured: Vec<Collection>,
    pub similar: Vec<ArtistSummary>,
}

/// An album page with its metadata and all tracks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumPage {
    pub id: String,
    pub title: String,
    pub cover: Option<String>,
    pub artists: Vec<ArtistLink>,
    pub year: Option<u16>,
    pub track_count: u16,
    pub tracks: Vec<Track>,
}

impl AlbumPage {
    pub fn artist_names(&self) -> String {
        self.artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(", ")
    }

    pub fn subtitle(&self) -> String {
        let artists = self.artist_names();
        let count = if self.track_count == 1 { "1 song".to_owned() } else { format!("{} songs", self.track_count) };
        match (self.year, artists.is_empty()) {
            (Some(year), false) => format!("{artists} • {year} • {count}"),
            (Some(year), true) => format!("{year} • {count}"),
            (None, false) => format!("{artists} • {count}"),
            (None, true) => count,
        }
    }
}

pub(crate) fn fetch_artist(rt: &tokio::runtime::Handle, rp: &RustyPipe, id: &str) -> Result<ArtistPage> {
    let query = rp.query();
    let artist = rt.block_on(query.clone().music_artist(id, true))?;
    let mut videos = Vec::new();
    if let Some(playlist_id) = &artist.videos_playlist_id
        && let Ok(playlist) = rt.block_on(query.music_playlist(playlist_id))
    {
        videos.extend(playlist.tracks.items.into_iter().take(VIDEO_LIMIT).map(Track::from));
    }
    Ok(artist_page(artist, videos))
}

pub(crate) fn fetch_album(rt: &tokio::runtime::Handle, rp: &RustyPipe, id: &str) -> Result<AlbumPage> {
    let album = rt.block_on(rp.query().music_album(id))?;
    Ok(album_page(album))
}

fn artist_page(artist: MusicArtist, videos: Vec<Track>) -> ArtistPage {
    let (albums, singles) = split_albums(artist.albums);
    ArtistPage {
        cover: pick_cover_sized(&artist.header_image, ARTIST_HEADER_PX),
        id: artist.id,
        name: artist.name,
        subscribers: artist.subscriber_count,
        description: artist.description,
        tracks: artist.tracks.into_iter().map(Track::from).collect(),
        albums,
        singles,
        videos,
        featured: artist.playlists.into_iter().map(playlist_collection).collect(),
        similar: artist.similar_artists.iter().map(artist_summary).collect(),
    }
}

fn album_page(album: rustypipe::model::MusicAlbum) -> AlbumPage {
    let artists = album.artists.into_iter().map(|artist| ArtistLink { id: artist.id, name: artist.name }).collect();
    let tracks: Vec<Track> = album.tracks.into_iter().map(Track::from).collect();
    AlbumPage {
        id: album.id,
        title: album.name,
        cover: pick_cover(&album.cover),
        artists,
        year: album.year,
        track_count: album.track_count,
        tracks,
    }
}

fn split_albums(albums: Vec<AlbumItem>) -> (Vec<Collection>, Vec<Collection>) {
    let mut releases = Vec::new();
    let mut singles = Vec::new();
    for album in albums {
        let collection = album_collection(&album);
        if matches!(album.album_type, AlbumType::Single) {
            singles.push(collection);
        } else {
            releases.push(collection);
        }
    }
    (releases, singles)
}

pub(crate) fn album_collection(album: &AlbumItem) -> Collection {
    let artists = artist_names(&album.artists);
    let subtitle = match album.year {
        Some(year) if !artists.is_empty() => format!("{artists} • {year}"),
        Some(year) => year.to_string(),
        None => artists,
    };
    Collection {
        id: album.id.clone(),
        kind: CollectionKind::Album,
        title: album.name.clone(),
        subtitle,
        cover: pick_cover(&album.cover),
    }
}

pub(crate) fn artist_summary(artist: &ArtistItem) -> ArtistSummary {
    ArtistSummary {
        id: artist.id.clone(),
        name: artist.name.clone(),
        cover: pick_cover(&artist.avatar),
        subscribers: artist.subscriber_count,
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
        cover: pick_cover(&playlist.thumbnail),
    }
}

fn artist_names(artists: &[ArtistId]) -> String {
    artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// `12.3M subscribers`, in the compact form YouTube Music uses.
pub fn format_subscribers(count: u64) -> String {
    const UNITS: &[(u64, &str)] = &[(1_000_000_000, "B"), (1_000_000, "M"), (1_000, "K")];
    for &(scale, suffix) in UNITS {
        if count >= scale {
            let value = count as f64 / scale as f64;
            let text = if value >= 100.0 { format!("{value:.0}") } else { format!("{value:.1}") };
            let text = text.trim_end_matches(".0");
            return format!("{text}{suffix} subscribers");
        }
    }
    if count == 1 { "1 subscriber".to_owned() } else { format!("{count} subscribers") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustypipe::model::{MusicAlbum, TrackItem};

    fn track_item(artists: &str, album: Option<&str>) -> TrackItem {
        let artists: Vec<ArtistId> = serde_json::from_str(artists).unwrap();
        let album: Option<rustypipe::model::AlbumId> = album.map(|album| serde_json::from_str(album).unwrap());
        serde_json::from_value(serde_json::json!({
            "id": "vid1",
            "name": "One More Time",
            "duration": 320,
            "cover": [{ "url": "https://lh3.googleusercontent.com/abc=w60-h60-l90-rj", "width": 60, "height": 60 }],
            "artists": artists,
            "artist_id": "UC1",
            "album": album,
            "view_count": null,
            "track_type": "track",
            "track_nr": null,
            "by_va": false
        }))
        .unwrap()
    }

    fn album_item(id: &str, name: &str, album_type: &str, year: u16) -> AlbumItem {
        serde_json::from_value(serde_json::json!({
            "id": id,
            "name": name,
            "cover": [{ "url": "https://lh3.googleusercontent.com/alb=w60-h60-l90-rj", "width": 60, "height": 60 }],
            "artists": [{ "id": "UC1", "name": "Daft Punk" }],
            "artist_id": "UC1",
            "album_type": album_type,
            "year": year,
            "by_va": false
        }))
        .unwrap()
    }

    #[test]
    fn track_item_keeps_structured_artist_and_album_links() {
        let item = track_item(
            r#"[{"id":"UC1","name":"Daft Punk"},{"id":null,"name":"Guest"}]"#,
            Some(r#"{"id":"MPREb_discovery","name":"Discovery"}"#),
        );
        let track = Track::from(item);
        assert_eq!(track.artists, "Daft Punk, Guest");
        assert_eq!(track.artist_links.len(), 2);
        assert_eq!(track.artist_links[0].id.as_deref(), Some("UC1"));
        assert_eq!(track.artist_links[1].id, None);
        assert_eq!(track.artist_links[1].name, "Guest");
        assert_eq!(track.album.as_deref(), Some("Discovery"));
        assert_eq!(track.album_id.as_deref(), Some("MPREb_discovery"));
    }

    #[test]
    fn splits_artist_albums_and_singles_into_shelves() {
        let albums = vec![
            album_item("MPREb_1", "Discovery", "album", 2001),
            album_item("MPREb_2", "Get Lucky", "single", 2013),
            album_item("MPREb_3", "Random Access Memories", "album", 2013),
        ];
        let (releases, singles) = split_albums(albums);
        assert_eq!(releases.iter().map(|c| c.id.as_str()).collect::<Vec<_>>(), ["MPREb_1", "MPREb_3"]);
        assert_eq!(singles.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Get Lucky"]);
        assert!(releases.iter().all(|c| c.kind == CollectionKind::Album));
        assert_eq!(releases[0].subtitle, "Daft Punk • 2001");
    }

    #[test]
    fn maps_album_page_metadata_and_tracks() {
        let album: MusicAlbum = serde_json::from_value(serde_json::json!({
            "id": "MPREb_discovery",
            "playlist_id": "OLAK5uy_x",
            "name": "Discovery",
            "cover": [{ "url": "https://lh3.googleusercontent.com/abc=w60-h60-l90-rj", "width": 60, "height": 60 }],
            "artists": [{ "id": "UC1", "name": "Daft Punk" }],
            "artist_id": "UC1",
            "description": null,
            "album_type": "album",
            "year": 2001,
            "by_va": false,
            "track_count": 1,
            "tracks": [{
                "id": "vid1", "name": "One More Time", "duration": 320,
                "cover": [],
                "artists": [{ "id": "UC1", "name": "Daft Punk" }],
                "artist_id": "UC1",
                "album": { "id": "MPREb_discovery", "name": "Discovery" },
                "view_count": null, "track_type": "track", "track_nr": 1, "by_va": false
            }],
            "variants": []
        }))
        .unwrap();
        let page = album_page(album);
        assert_eq!(page.title, "Discovery");
        assert_eq!(page.year, Some(2001));
        assert_eq!(page.track_count, 1);
        assert_eq!(page.tracks.len(), 1);
        assert_eq!(page.tracks[0].album_id.as_deref(), Some("MPREb_discovery"));
        assert_eq!(page.artists[0].id.as_deref(), Some("UC1"));
        assert_eq!(page.subtitle(), "Daft Punk • 2001 • 1 song");
        assert_eq!(page.cover.as_deref(), Some("https://lh3.googleusercontent.com/abc=w160-h160-l90-rj"));
    }

    #[test]
    fn maps_artist_page_tracks_albums_playlists_and_similar_artists() {
        let artist: MusicArtist = serde_json::from_value(serde_json::json!({
            "id": "UC1",
            "name": "Daft Punk",
            "header_image": [{ "url": "https://lh3.googleusercontent.com/head=w1200-h1200-l90-rj", "width": 1200, "height": 1200 }],
            "description": "Electronic duo",
            "wikipedia_url": null,
            "subscriber_count": 9000000,
            "tracks": [{
                "id": "vid1", "name": "One More Time", "duration": null,
                "cover": [], "artists": [{ "id": "UC1", "name": "Daft Punk" }],
                "artist_id": "UC1", "album": null, "view_count": null,
                "track_type": "track", "track_nr": null, "by_va": false
            }],
            "albums": [
                { "id": "MPREb_1", "name": "Discovery", "cover": [], "artists": [{ "id": "UC1", "name": "Daft Punk" }],
                  "artist_id": "UC1", "album_type": "album", "year": 2001, "by_va": false },
                { "id": "MPREb_2", "name": "Get Lucky", "cover": [], "artists": [{ "id": "UC1", "name": "Daft Punk" }],
                  "artist_id": "UC1", "album_type": "single", "year": 2013, "by_va": false }
            ],
            "playlists": [{ "id": "PL_feat", "name": "Electronic Classics", "thumbnail": [],
                "channel": null, "track_count": 42, "from_ytm": true, "is_podcast": false }],
            "similar_artists": [{ "id": "UC2", "name": "Justice",
                "avatar": [{ "url": "https://lh3.googleusercontent.com/j=w60-h60-l90-rj", "width": 60, "height": 60 }],
                "subscriber_count": 1200000 }],
            "tracks_playlist_id": null,
            "videos_playlist_id": null,
            "radio_id": null
        }))
        .unwrap();
        let page = artist_page(artist, Vec::new());
        assert_eq!(page.name, "Daft Punk");
        assert_eq!(page.subscribers, Some(9_000_000));
        assert_eq!(page.tracks.len(), 1);
        assert_eq!(page.albums.len(), 1);
        assert_eq!(page.singles.len(), 1);
        assert_eq!(page.featured[0].title, "Electronic Classics");
        assert_eq!(page.similar[0].name, "Justice");
        assert_eq!(page.similar[0].subscribers, Some(1_200_000));
        assert_eq!(page.cover.as_deref(), Some("https://lh3.googleusercontent.com/head=w320-h320-l90-rj"));
        let item: TrackItem = track_item(r#"[{"id":"UC1","name":"Daft Punk"}]"#, None);
        assert_eq!(Track::from(item).artist_links.len(), 1);
    }

    #[test]
    fn formats_subscriber_counts() {
        assert_eq!(format_subscribers(1_200_000), "1.2M subscribers");
        assert_eq!(format_subscribers(9_000_000), "9M subscribers");
        assert_eq!(format_subscribers(12_340_000), "12.3M subscribers");
        assert_eq!(format_subscribers(45_600), "45.6K subscribers");
        assert_eq!(format_subscribers(1), "1 subscriber");
    }
}
