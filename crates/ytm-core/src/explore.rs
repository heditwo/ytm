//! YouTube Music's Explore page: new releases, charts and moods and genres, with disk caches.

use std::fs;
use std::path::{Path, PathBuf};

use rustypipe::client::{ClientType, RustyPipe};
use rustypipe::model::{AlbumItem, ArtistItem, MusicPlaylistItem};
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::discover::{Collection, CollectionKind, Shelf, ShelfItem};
use crate::model::pick_cover;
use crate::{Error, Result, Track, paths};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Genre {
    /// Opaque YouTube Music params token for the genre page.
    pub id: String,
    pub name: String,
    pub is_mood: bool,
    /// Packed `[Alpha][R][G][B]` color from YouTube Music.
    pub color: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExplorePage {
    pub shelves: Vec<Shelf>,
    pub genres: Vec<Genre>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenrePage {
    pub id: String,
    pub title: String,
    pub shelves: Vec<Shelf>,
}

pub struct Explore {
    rt: Handle,
    rp: RustyPipe,
    cache_dir: PathBuf,
}

impl Explore {
    pub(crate) fn new(rt: Handle, rp: RustyPipe, cache_dir: PathBuf) -> Self {
        Self { rt, rp, cache_dir }
    }

    /// Loads new releases, charts and the mood and genre list, and refreshes the disk cache.
    pub fn explore(&self) -> Result<ExplorePage> {
        let query = self.query();
        let albums = self.rt.block_on(query.music_new_albums())?;
        let videos = self.rt.block_on(query.music_new_videos())?;
        let charts = self.rt.block_on(query.music_charts(None))?;
        let genres = self.rt.block_on(query.music_genres())?;

        let mut shelves = Vec::new();
        let album_items =
            albums.into_iter().map(|album| ShelfItem::Collection(album_collection(album))).collect::<Vec<_>>();
        push_shelf(&mut shelves, "New albums", album_items);
        let video_items = videos.into_iter().map(|track| ShelfItem::Track(Track::from(track))).collect::<Vec<_>>();
        push_shelf(&mut shelves, "New videos", video_items);
        let top_songs =
            charts.top_tracks.into_iter().map(|track| ShelfItem::Track(Track::from(track))).collect::<Vec<_>>();
        push_shelf(&mut shelves, "Top songs", top_songs);
        let trending =
            charts.trending_tracks.into_iter().map(|track| ShelfItem::Track(Track::from(track))).collect::<Vec<_>>();
        push_shelf(&mut shelves, "Trending videos", trending);
        let artists = charts
            .artists
            .into_iter()
            .map(|artist| ShelfItem::Collection(artist_collection(artist)))
            .collect::<Vec<_>>();
        push_shelf(&mut shelves, "Top artists", artists);
        let chart_playlists = charts
            .playlists
            .into_iter()
            .map(|playlist| ShelfItem::Collection(playlist_collection(playlist)))
            .collect::<Vec<_>>();
        push_shelf(&mut shelves, "Charts", chart_playlists);

        let genres = genres
            .into_iter()
            .map(|genre| Genre {
                id: genre.id,
                name: genre.name,
                is_mood: genre.is_mood,
                color: (genre.color != 0).then_some(genre.color),
            })
            .collect();
        let page = ExplorePage { shelves, genres };
        self.write_cache(&self.explore_file(), &explore_to_value(&page));
        Ok(page)
    }

    pub fn cached_explore(&self) -> Option<ExplorePage> {
        let raw = fs::read_to_string(self.explore_file()).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        explore_from_value(&value)
    }

    /// Loads one genre or mood page and refreshes its disk cache.
    pub fn genre(&self, id: &str) -> Result<GenrePage> {
        let genre = self.rt.block_on(self.query().music_genre(id))?;
        let mut shelves = Vec::new();
        for section in genre.sections {
            let items = section
                .playlists
                .into_iter()
                .map(|playlist| ShelfItem::Collection(playlist_collection(playlist)))
                .collect::<Vec<_>>();
            let title = if section.name.trim().is_empty() { genre.name.clone() } else { section.name };
            push_shelf(&mut shelves, &title, items);
        }
        let page = GenrePage { id: genre.id, title: genre.name, shelves };
        self.write_cache(&self.genre_file(id), &genre_to_value(&page));
        Ok(page)
    }

    pub fn cached_genre(&self, id: &str) -> Option<GenrePage> {
        let raw = fs::read_to_string(self.genre_file(id)).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        genre_from_value(&value)
    }

    fn query(&self) -> rustypipe::client::RustyPipeQuery {
        let query = self.rp.query();
        if query.auth_enabled(ClientType::DesktopMusic) { query.authenticated() } else { query }
    }

    fn explore_file(&self) -> PathBuf {
        self.cache_dir.join("explore.json")
    }

    fn genre_file(&self, id: &str) -> PathBuf {
        self.cache_dir.join(format!("genre-{:016x}.json", fnv1a(id)))
    }

    fn write_cache(&self, path: &Path, value: &Value) {
        let result = (|| -> Result<()> {
            paths::ensure_private_dir(&self.cache_dir)?;
            let raw = serde_json::to_string(value)
                .map_err(|err| Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err)))?;
            paths::write_private(path, &raw)
        })();
        if let Err(err) = result {
            eprintln!("ytm: could not write {}: {err}", path.display());
        }
    }
}

fn fnv1a(text: &str) -> u64 {
    text.bytes()
        .fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3))
}

fn kind_str(kind: CollectionKind) -> &'static str {
    match kind {
        CollectionKind::Playlist => "playlist",
        CollectionKind::Album => "album",
        CollectionKind::Mix => "mix",
        CollectionKind::Artist => "artist",
    }
}

fn push_shelf(shelves: &mut Vec<Shelf>, title: &str, items: Vec<ShelfItem>) {
    if !items.is_empty() {
        shelves.push(Shelf { title: title.to_owned(), items });
    }
}

fn album_collection(album: AlbumItem) -> Collection {
    let artists = album.artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(", ");
    let subtitle = match album.year {
        Some(year) if !artists.is_empty() => format!("{artists} • {year}"),
        Some(year) => year.to_string(),
        None => artists,
    };
    Collection {
        id: album.id,
        kind: CollectionKind::Album,
        title: album.name,
        subtitle,
        cover: pick_cover(&album.cover),
    }
}

fn playlist_collection(playlist: MusicPlaylistItem) -> Collection {
    let subtitle = if let Some(count) = playlist.track_count {
        format!("{count} songs")
    } else if let Some(channel) = &playlist.channel {
        channel.name.clone()
    } else {
        String::new()
    };
    let kind = if playlist.id.starts_with("RD") { CollectionKind::Mix } else { CollectionKind::Playlist };
    Collection { id: playlist.id, kind, title: playlist.name, subtitle, cover: pick_cover(&playlist.thumbnail) }
}

fn artist_collection(artist: ArtistItem) -> Collection {
    Collection {
        id: artist.id,
        kind: CollectionKind::Artist,
        title: artist.name,
        subtitle: "Artist".to_owned(),
        cover: pick_cover(&artist.avatar),
    }
}

fn explore_to_value(page: &ExplorePage) -> Value {
    json!({
        "shelves": shelves_to_value(&page.shelves),
        "genres": page.genres.iter().map(|genre| json!({
            "id": &genre.id,
            "name": &genre.name,
            "is_mood": genre.is_mood,
            "color": genre.color,
        })).collect::<Vec<_>>(),
    })
}

fn explore_from_value(value: &Value) -> Option<ExplorePage> {
    let shelves = shelves_from_value(value.get("shelves")?)?;
    let genres = value
        .get("genres")?
        .as_array()?
        .iter()
        .map(|genre| {
            Some(Genre {
                id: genre.get("id")?.as_str()?.to_owned(),
                name: genre.get("name")?.as_str()?.to_owned(),
                is_mood: genre.get("is_mood")?.as_bool()?,
                color: genre.get("color").and_then(Value::as_u64).map(|color| color as u32),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(ExplorePage { shelves, genres })
}

fn genre_to_value(page: &GenrePage) -> Value {
    json!({
        "id": &page.id,
        "title": &page.title,
        "shelves": shelves_to_value(&page.shelves),
    })
}

fn genre_from_value(value: &Value) -> Option<GenrePage> {
    Some(GenrePage {
        id: value.get("id")?.as_str()?.to_owned(),
        title: value.get("title")?.as_str()?.to_owned(),
        shelves: shelves_from_value(value.get("shelves")?)?,
    })
}

fn shelves_to_value(shelves: &[Shelf]) -> Value {
    Value::Array(
        shelves
            .iter()
            .map(|shelf| {
                json!({
                    "title": &shelf.title,
                    "items": shelf.items.iter().map(shelf_item_to_value).collect::<Vec<_>>(),
                })
            })
            .collect(),
    )
}

fn shelf_item_to_value(item: &ShelfItem) -> Value {
    match item {
        ShelfItem::Track(track) => json!({
            "type": "track",
            "id": &track.id,
            "title": &track.title,
            "artists": &track.artists,
            "artist_links": track.artist_links.iter().map(|link| json!({ "id": &link.id, "name": &link.name })).collect::<Vec<_>>(),
            "album": &track.album,
            "album_id": &track.album_id,
            "duration": track.duration,
            "cover": &track.cover,
        }),
        ShelfItem::Collection(collection) => json!({
            "type": "collection",
            "id": &collection.id,
            "kind": kind_str(collection.kind),
            "title": &collection.title,
            "subtitle": &collection.subtitle,
            "cover": &collection.cover,
        }),
    }
}

fn shelves_from_value(value: &Value) -> Option<Vec<Shelf>> {
    let mut shelves = Vec::new();
    for entry in value.as_array()? {
        let title = entry.get("title")?.as_str()?.to_owned();
        let items = entry.get("items")?.as_array()?.iter().filter_map(shelf_item_from_value).collect::<Vec<_>>();
        if !items.is_empty() {
            shelves.push(Shelf { title, items });
        }
    }
    Some(shelves)
}

fn shelf_item_from_value(value: &Value) -> Option<ShelfItem> {
    match value.get("type")?.as_str()? {
        "track" => Some(ShelfItem::Track(Track {
            id: value.get("id")?.as_str()?.to_owned(),
            title: value.get("title")?.as_str()?.to_owned(),
            artists: value.get("artists").and_then(Value::as_str).unwrap_or_default().to_owned(),
            artist_links: value
                .get("artist_links")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(|link| {
                    Some(crate::ArtistLink {
                        id: link.get("id").and_then(Value::as_str).map(str::to_owned),
                        name: link.get("name")?.as_str()?.to_owned(),
                    })
                })
                .collect(),
            album: value.get("album").and_then(Value::as_str).map(str::to_owned),
            album_id: value.get("album_id").and_then(Value::as_str).map(str::to_owned),
            duration: value.get("duration").and_then(Value::as_u64).map(|duration| duration as u32),
            cover: value.get("cover").and_then(Value::as_str).map(str::to_owned),
        })),
        "collection" => {
            let kind = match value.get("kind")?.as_str()? {
                "playlist" => CollectionKind::Playlist,
                "album" => CollectionKind::Album,
                "mix" => CollectionKind::Mix,
                "artist" => CollectionKind::Artist,
                _ => return None,
            };
            Some(ShelfItem::Collection(Collection {
                id: value.get("id")?.as_str()?.to_owned(),
                kind,
                title: value.get("title")?.as_str()?.to_owned(),
                subtitle: value.get("subtitle").and_then(Value::as_str).unwrap_or_default().to_owned(),
                cover: value.get("cover").and_then(Value::as_str).map(str::to_owned),
            }))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collection(id: &str, kind: CollectionKind, title: &str) -> Collection {
        Collection { id: id.into(), kind, title: title.into(), subtitle: "Sub".into(), cover: None }
    }

    #[test]
    fn explores_and_genre_pages_round_trip_through_json() {
        let page = ExplorePage {
            shelves: vec![
                Shelf {
                    title: "New albums".into(),
                    items: vec![
                        ShelfItem::Collection(collection("MPREb_1", CollectionKind::Album, "Album")),
                        ShelfItem::Collection(collection("UC_1", CollectionKind::Artist, "Artist")),
                    ],
                },
                Shelf {
                    title: "Top songs".into(),
                    items: vec![ShelfItem::Track(Track {
                        id: "v1".into(),
                        title: "Song".into(),
                        artists: "Someone".into(),
                        artist_links: vec![],
                        album: None,
                        album_id: None,
                        duration: Some(180),
                        cover: Some("https://example.com/a".into()),
                    })],
                },
            ],
            genres: vec![
                Genre { id: "g1".into(), name: "Pop".into(), is_mood: false, color: Some(0xFF112233) },
                Genre { id: "m1".into(), name: "Chill".into(), is_mood: true, color: None },
            ],
        };
        let encoded = explore_to_value(&page);
        assert_eq!(explore_from_value(&encoded).unwrap(), page);

        let genre = GenrePage {
            id: "g1".into(),
            title: "Pop".into(),
            shelves: vec![Shelf {
                title: "Pop hits".into(),
                items: vec![ShelfItem::Collection(collection("PL1", CollectionKind::Playlist, "Hits"))],
            }],
        };
        let encoded = genre_to_value(&genre);
        assert_eq!(genre_from_value(&encoded).unwrap(), genre);
        assert!(genre_from_value(&explore_to_value(&page)).is_none());
    }

    #[test]
    fn genre_cache_names_are_stable_and_distinct() {
        assert_eq!(fnv1a("g1"), fnv1a("g1"));
        assert_ne!(fnv1a("g1"), fnv1a("g2"));
    }
}
