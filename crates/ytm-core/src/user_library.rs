//! The signed-in user's Library: saved playlists, albums, songs, subscribed artists, podcasts
//! and uploads, with a disk cache for an instant first paint.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use rustypipe::client::{ClientType, RustyPipe, RustyPipeQuery};
use rustypipe::model::{AlbumItem, ArtistItem, MusicPlaylistItem};
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::artist::artist_summary;
use crate::discover::{Collection, CollectionKind};
use crate::model::{COVER_PX, pick_cover, resize_googleusercontent};
use crate::{ArtistLink, ArtistSummary, Error, Result, Track, paths};

const LIBRARY_LIMIT: usize = 5_000;
const RAW_PAGE_LIMIT: usize = 50;
const PODCASTS_BROWSE: &str = "FEmusic_library_non_music_audio_list";
const UPLOADS_TRACKS_BROWSE: &str = "FEmusic_library_privately_owned_tracks";
const UPLOADS_RELEASES_BROWSE: &str = "FEmusic_library_privately_owned_releases";

/// Everything the Library page shows, in YouTube Music's order (most recently added first).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryData {
    pub playlists: Vec<Collection>,
    pub albums: Vec<Collection>,
    pub songs: Vec<Track>,
    pub artists: Vec<ArtistSummary>,
    pub podcasts: Vec<Collection>,
    pub upload_tracks: Vec<Track>,
    pub upload_albums: Vec<Collection>,
}

/// Fetches the Library sections and keeps the last good copy on disk.
pub struct UserLibrary {
    rt: Handle,
    rp: RustyPipe,
    cache_dir: PathBuf,
}

impl UserLibrary {
    pub(crate) fn new(rt: Handle, rp: RustyPipe, cache_dir: PathBuf) -> Self {
        Self { rt, rp, cache_dir }
    }

    /// Loads every section. Saved lists are required; podcasts and uploads fall back to empty
    /// when YouTube does not expose them for this account.
    pub fn library(&self) -> Result<LibraryData> {
        let query = self.rp.query();
        if !query.auth_enabled(ClientType::DesktopMusic) {
            return Err(Error::Action("Sign in to see your library".into()));
        }
        let query = query.authenticated();
        let (playlists, albums, songs, artists, podcasts, upload_tracks, upload_albums) = self.rt.block_on(async {
            tokio::join!(
                fetch_playlists(query.clone()),
                fetch_albums(query.clone()),
                fetch_songs(query.clone()),
                fetch_artists(query.clone()),
                fetch_podcasts(query.clone()),
                fetch_upload_tracks(query.clone()),
                fetch_upload_albums(query.clone()),
            )
        });
        let data = LibraryData {
            playlists: playlists?,
            albums: albums?,
            songs: songs?,
            artists: artists?,
            podcasts: podcasts.unwrap_or_else(|err| {
                eprintln!("ytm: could not load library podcasts: {err}");
                Vec::new()
            }),
            upload_tracks: upload_tracks.unwrap_or_else(|err| {
                eprintln!("ytm: could not load library uploads: {err}");
                Vec::new()
            }),
            upload_albums: upload_albums.unwrap_or_else(|err| {
                eprintln!("ytm: could not load library upload albums: {err}");
                Vec::new()
            }),
        };
        self.write_cache(&self.cache_file(), &library_to_value(&data));
        Ok(data)
    }

    /// The last Library loaded from disk, for an instant first paint.
    pub fn cached(&self) -> Option<LibraryData> {
        let raw = fs::read_to_string(self.cache_file()).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        library_from_value(&value)
    }

    fn cache_file(&self) -> PathBuf {
        self.cache_dir.join("library.json")
    }

    fn write_cache(&self, path: &Path, value: &Value) {
        let result = (|| -> Result<()> {
            paths::ensure_private_dir(&self.cache_dir)?;
            let raw = serde_json::to_string(value)
                .map_err(|err| Error::Io(io::Error::new(io::ErrorKind::InvalidData, err)))?;
            paths::write_private(path, &raw)
        })();
        if let Err(err) = result {
            eprintln!("ytm: could not write {}: {err}", path.display());
        }
    }
}

async fn fetch_playlists(query: RustyPipeQuery) -> Result<Vec<Collection>> {
    let mut page = query.clone().music_saved_playlists().await?;
    page.extend_all(&query).await?;
    Ok(page.items.into_iter().take(LIBRARY_LIMIT).map(saved_playlist).collect())
}

async fn fetch_albums(query: RustyPipeQuery) -> Result<Vec<Collection>> {
    let mut page = query.clone().music_saved_albums().await?;
    page.extend_all(&query).await?;
    Ok(page.items.into_iter().take(LIBRARY_LIMIT).map(saved_album).collect())
}

async fn fetch_artists(query: RustyPipeQuery) -> Result<Vec<ArtistSummary>> {
    let mut page = query.clone().music_saved_artists().await?;
    page.extend_all(&query).await?;
    Ok(page.items.into_iter().take(LIBRARY_LIMIT).map(|artist| saved_artist(&artist)).collect())
}

async fn fetch_songs(query: RustyPipeQuery) -> Result<Vec<Track>> {
    let mut page = query.clone().music_saved_tracks().await?;
    while page.items.len() < LIBRARY_LIMIT && page.ctoken.is_some() {
        let before = page.items.len();
        if !page.extend(&query).await? || page.items.len() <= before {
            break;
        }
    }
    Ok(page.items.into_iter().take(LIBRARY_LIMIT).map(Track::from).collect())
}

async fn fetch_podcasts(query: RustyPipeQuery) -> Result<Vec<Collection>> {
    let first = browse_raw(&query, &json!({ "browseId": PODCASTS_BROWSE })).await?;
    let mut podcasts = parse_podcast_grid(&first);
    let mut token = library_continuation(&first);
    let mut pages = 1;
    while let Some(next) = token.take() {
        if pages >= RAW_PAGE_LIMIT {
            break;
        }
        let response = browse_raw(&query, &json!({ "continuation": next })).await?;
        podcasts.extend(parse_podcast_grid(&response));
        token = library_continuation(&response);
        pages += 1;
    }
    Ok(podcasts)
}

async fn fetch_upload_tracks(query: RustyPipeQuery) -> Result<Vec<Track>> {
    let first = browse_raw(&query, &json!({ "browseId": UPLOADS_TRACKS_BROWSE })).await?;
    let mut tracks = parse_upload_tracks(&first);
    let mut token = library_continuation(&first);
    let mut pages = 1;
    while let Some(next) = token.take() {
        if pages >= RAW_PAGE_LIMIT || tracks.len() >= LIBRARY_LIMIT {
            break;
        }
        let response = browse_raw(&query, &json!({ "continuation": next })).await?;
        tracks.extend(parse_upload_tracks(&response));
        token = library_continuation(&response);
        pages += 1;
    }
    tracks.truncate(LIBRARY_LIMIT);
    Ok(tracks)
}

async fn fetch_upload_albums(query: RustyPipeQuery) -> Result<Vec<Collection>> {
    let first = browse_raw(&query, &json!({ "browseId": UPLOADS_RELEASES_BROWSE })).await?;
    let mut albums = parse_upload_albums(&first);
    let mut token = library_continuation(&first);
    let mut pages = 1;
    while let Some(next) = token.take() {
        if pages >= RAW_PAGE_LIMIT {
            break;
        }
        let response = browse_raw(&query, &json!({ "continuation": next })).await?;
        albums.extend(parse_upload_albums(&response));
        token = library_continuation(&response);
        pages += 1;
    }
    Ok(albums)
}

async fn browse_raw(query: &RustyPipeQuery, body: &Value) -> Result<Value> {
    let raw = query.clone().raw(ClientType::DesktopMusic, "browse", body).await?;
    serde_json::from_str(&raw).map_err(|err| Error::Io(io::Error::new(io::ErrorKind::InvalidData, err)))
}

fn saved_playlist(item: MusicPlaylistItem) -> Collection {
    let subtitle = if let Some(count) = item.track_count {
        format!("{count} songs")
    } else if let Some(channel) = &item.channel {
        channel.name.clone()
    } else if item.from_ytm {
        "Auto playlist".to_owned()
    } else {
        "Playlist".to_owned()
    };
    Collection {
        kind: if item.id.starts_with("RD") { CollectionKind::Mix } else { CollectionKind::Playlist },
        cover: pick_cover(&item.thumbnail),
        id: item.id,
        title: item.name,
        subtitle,
    }
}

fn saved_album(item: AlbumItem) -> Collection {
    let artists = item.artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(", ");
    let subtitle = match (item.year, artists.is_empty()) {
        (Some(year), false) => format!("{artists} • {year}"),
        (Some(year), true) => year.to_string(),
        (None, false) => artists,
        (None, true) => "Album".to_owned(),
    };
    Collection {
        id: item.id.clone(),
        kind: CollectionKind::Album,
        title: item.name.clone(),
        subtitle,
        cover: pick_cover(&item.cover),
    }
}

fn saved_artist(artist: &ArtistItem) -> ArtistSummary {
    artist_summary(artist)
}

/// The music shelf or grid renderer of a library response, including continuations.
fn library_body(response: &Value) -> Option<&Value> {
    if let Some(continuation) = response.get("continuationContents") {
        if let Some(shelf) = continuation.get("musicShelfContinuation") {
            return Some(shelf);
        }
        if let Some(grid) = continuation.get("gridContinuation") {
            return Some(grid);
        }
    }
    let sections = response
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents")
        .and_then(Value::as_array)?;
    sections.iter().find_map(|section| {
        section
            .get("musicShelfRenderer")
            .or_else(|| section.get("gridRenderer"))
            .or_else(|| section.pointer("/itemSectionRenderer/contents/0/musicShelfRenderer"))
            .or_else(|| section.pointer("/itemSectionRenderer/contents/0/gridRenderer"))
    })
}

fn library_continuation(response: &Value) -> Option<String> {
    let body = library_body(response)?;
    let continuations = body.get("continuations")?.as_array()?;
    continuations.iter().find_map(|entry| {
        entry
            .pointer("/nextContinuationData/continuation")
            .or_else(|| entry.pointer("/continuationCommand/token"))
            .and_then(Value::as_str)
            .map(str::to_owned)
    })
}

fn body_items(body: &Value) -> &[Value] {
    body.get("items").or_else(|| body.get("contents")).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn parse_podcast_grid(response: &Value) -> Vec<Collection> {
    let Some(body) = library_body(response) else { return Vec::new() };
    body_items(body).iter().filter_map(parse_two_row_collection).collect()
}

fn parse_upload_albums(response: &Value) -> Vec<Collection> {
    let Some(body) = library_body(response) else { return Vec::new() };
    body_items(body).iter().filter_map(parse_two_row_collection).collect()
}

fn parse_upload_tracks(response: &Value) -> Vec<Track> {
    let Some(body) = library_body(response) else { return Vec::new() };
    body_items(body).iter().filter_map(parse_responsive_track).collect()
}

fn parse_two_row_collection(item: &Value) -> Option<Collection> {
    let body = item.get("musicTwoRowItemRenderer")?;
    let endpoint = body.get("navigationEndpoint").filter(|value| value.is_object()).or_else(|| {
        body.pointer("/title/runs").and_then(Value::as_array).and_then(|runs| {
            runs.iter().find_map(|run| {
                run.get("navigationEndpoint").filter(|endpoint| endpoint.get("browseEndpoint").is_some())
            })
        })
    })?;
    let browse = endpoint.get("browseEndpoint")?;
    let browse_id = browse.get("browseId")?.as_str()?;
    let id = browse_id.strip_prefix("VL").unwrap_or(browse_id);
    if id.is_empty() {
        return None;
    }
    let page_type = browse
        .pointer("/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        .and_then(Value::as_str);
    let kind = match page_type {
        Some("MUSIC_PAGE_TYPE_ALBUM") => CollectionKind::Album,
        Some("MUSIC_PAGE_TYPE_ARTIST") => CollectionKind::Artist,
        _ if id.starts_with("MPREb") => CollectionKind::Album,
        _ if id.starts_with("RD") => CollectionKind::Mix,
        _ => CollectionKind::Playlist,
    };
    let title = body.get("title").map(text_runs)?;
    if title.is_empty() {
        return None;
    }
    let subtitle = body.get("subtitle").map(text_runs).unwrap_or_default();
    Some(Collection {
        id: id.to_owned(),
        kind,
        title,
        subtitle: subtitle.trim().to_owned(),
        cover: cover_from_item(body),
    })
}

fn parse_responsive_track(item: &Value) -> Option<Track> {
    let body = item.get("musicResponsiveListItemRenderer")?;
    let id = responsive_video_id(body)?;
    let mut columns = flex_texts(body);
    let title = columns.first()?.trim().to_owned();
    if title.is_empty() {
        return None;
    }
    columns.extend(fixed_texts(body));
    let segments = columns.iter().skip(1).flat_map(|column| column.split('•')).collect::<Vec<_>>();
    let (artists, album, duration) = parse_meta_segments(&segments);
    let (artist_links, album_id) = links_from_columns(body);
    Some(Track {
        id: id.to_owned(),
        title,
        artists,
        artist_links,
        album,
        album_id,
        duration,
        cover: cover_from_item(body),
    })
}

fn responsive_video_id(item: &Value) -> Option<&str> {
    item.pointer("/playlistItemData/videoId")
        .and_then(Value::as_str)
        .or_else(|| {
            item.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })
        .or_else(|| item.pointer("/navigationEndpoint/watchEndpoint/videoId").and_then(Value::as_str))
        .or_else(|| {
            item.pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs")
                .and_then(Value::as_array)
                .and_then(|runs| {
                    runs.iter().find_map(|run| {
                        run.pointer("/navigationEndpoint/watchEndpoint/videoId").and_then(Value::as_str)
                    })
                })
        })
        .or_else(|| {
            item.pointer("/menu/menuRenderer/items")
                .and_then(Value::as_array)
                .and_then(|entries| {
                    entries.iter().find_map(|entry| {
                        entry
                            .pointer("/menuServiceItemRenderer/serviceEndpoint/queueAddEndpoint/queueTarget/videoId")
                            .or_else(|| entry.pointer("/menuServiceItemRenderer/serviceEndpoint/watchEndpoint/videoId"))
                            .and_then(Value::as_str)
                    })
                })
        })
}

fn text_runs(value: &Value) -> String {
    if let Some(runs) = value.get("runs").and_then(Value::as_array) {
        return runs.iter().filter_map(|run| run.get("text").and_then(Value::as_str)).collect();
    }
    value.get("simpleText").and_then(Value::as_str).or_else(|| value.as_str()).unwrap_or_default().to_owned()
}

fn flex_texts(item: &Value) -> Vec<String> {
    item.get("flexColumns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|column| {
            column
                .get("musicResponsiveListItemFlexColumnRenderer")
                .and_then(|renderer| renderer.get("text"))
                .map(text_runs)
                .unwrap_or_default()
        })
        .collect()
}

fn fixed_texts(item: &Value) -> Vec<String> {
    item.get("fixedColumns")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|column| {
            column
                .get("musicResponsiveListItemFixedColumnRenderer")
                .and_then(|renderer| renderer.get("text"))
                .map(text_runs)
                .unwrap_or_default()
        })
        .collect()
}

fn links_from_columns(item: &Value) -> (Vec<ArtistLink>, Option<String>) {
    let mut artists = Vec::new();
    let mut album_id = None;
    let columns = item.get("flexColumns").and_then(Value::as_array).into_iter().flatten().skip(1);
    for column in columns {
        let Some(runs) =
            column.pointer("/musicResponsiveListItemFlexColumnRenderer/text/runs").and_then(Value::as_array)
        else {
            continue;
        };
        for run in runs {
            let Some(name) = run.get("text").and_then(Value::as_str).map(str::trim) else { continue };
            if name.is_empty() {
                continue;
            }
            let Some(browse) = run.pointer("/navigationEndpoint/browseEndpoint") else { continue };
            let Some(id) = browse.get("browseId").and_then(Value::as_str) else { continue };
            let page_type = browse
                .pointer("/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                .and_then(Value::as_str);
            match page_type {
                Some("MUSIC_PAGE_TYPE_ARTIST") => {
                    if !artists.iter().any(|existing: &ArtistLink| existing.name == name) {
                        artists.push(ArtistLink { id: Some(id.to_owned()), name: name.to_owned() });
                    }
                }
                Some("MUSIC_PAGE_TYPE_ALBUM") if album_id.is_none() => album_id = Some(id.to_owned()),
                _ => {}
            }
        }
    }
    (artists, album_id)
}

fn parse_meta_segments(segments: &[&str]) -> (String, Option<String>, Option<u32>) {
    let mut artists = None;
    let mut album = None;
    let mut duration = None;
    for segment in segments {
        let segment = segment.trim();
        if segment.is_empty() {
            continue;
        }
        if artists.is_none() && is_type_label(segment) {
            continue;
        }
        if let Some(seconds) = parse_duration(segment) {
            if duration.is_none() {
                duration = Some(seconds);
            }
            continue;
        }
        if is_metadata(segment) {
            continue;
        }
        if artists.is_none() {
            artists = Some(segment.to_owned());
        } else if album.is_none() {
            album = Some(segment.to_owned());
        }
    }
    (artists.unwrap_or_default(), album, duration)
}

fn is_type_label(segment: &str) -> bool {
    matches!(segment, "Song" | "Video" | "Episode" | "Explicit" | "Clean")
}

fn is_metadata(segment: &str) -> bool {
    let lower = segment.to_ascii_lowercase();
    lower.ends_with(" views")
        || lower.ends_with(" view")
        || lower.ends_with(" plays")
        || lower.ends_with(" likes")
        || lower.ends_with(" subscribers")
        || lower.ends_with(" subscriber")
}

fn parse_duration(text: &str) -> Option<u32> {
    let parts = text.split(':').collect::<Vec<_>>();
    let number = |part: &str| part.parse::<u32>().ok();
    match parts.as_slice() {
        [minutes, seconds] => Some(number(minutes)? * 60 + number(seconds)?),
        [hours, minutes, seconds] => Some(number(hours)? * 3600 + number(minutes)? * 60 + number(seconds)?),
        _ => None,
    }
}

fn cover_from_item(item: &Value) -> Option<String> {
    let thumbs = item
        .pointer("/thumbnailRenderer/musicThumbnailRenderer/thumbnail/thumbnails")
        .or_else(|| item.pointer("/thumbnail/musicThumbnailRenderer/thumbnail/thumbnails"))
        .or_else(|| item.pointer("/thumbnail/thumbnails"))
        .and_then(Value::as_array)?;
    let mut best: Option<(&str, u32)> = None;
    let mut largest: Option<(&str, u32)> = None;
    for thumb in thumbs {
        let Some(url) = thumb.get("url").and_then(Value::as_str) else { continue };
        let width = thumb.get("width").and_then(Value::as_u64).unwrap_or(0) as u32;
        if width >= COVER_PX && best.is_none_or(|(_, best_width)| width < best_width) {
            best = Some((url, width));
        }
        if largest.is_none_or(|(_, largest_width)| width > largest_width) {
            largest = Some((url, width));
        }
    }
    let (url, _) = best.or(largest)?;
    Some(resize_googleusercontent(url))
}

fn kind_name(kind: CollectionKind) -> &'static str {
    match kind {
        CollectionKind::Playlist => "playlist",
        CollectionKind::Album => "album",
        CollectionKind::Mix => "mix",
        CollectionKind::Artist => "artist",
    }
}

fn kind_from_name(name: &str) -> Option<CollectionKind> {
    match name {
        "playlist" => Some(CollectionKind::Playlist),
        "album" => Some(CollectionKind::Album),
        "mix" => Some(CollectionKind::Mix),
        "artist" => Some(CollectionKind::Artist),
        _ => None,
    }
}

fn collection_to_value(collection: &Collection) -> Value {
    json!({
        "id": collection.id,
        "kind": kind_name(collection.kind),
        "title": collection.title,
        "subtitle": collection.subtitle,
        "cover": collection.cover,
    })
}

fn collection_from_value(value: &Value) -> Option<Collection> {
    Some(Collection {
        id: value.get("id")?.as_str()?.to_owned(),
        kind: kind_from_name(value.get("kind")?.as_str()?)?,
        title: value.get("title")?.as_str()?.to_owned(),
        subtitle: value.get("subtitle").and_then(Value::as_str).unwrap_or_default().to_owned(),
        cover: value.get("cover").and_then(Value::as_str).map(str::to_owned),
    })
}

fn collections_to_value(items: &[Collection]) -> Value {
    Value::Array(items.iter().map(collection_to_value).collect())
}

fn collections_from_value(value: &Value) -> Option<Vec<Collection>> {
    value.as_array()?.iter().map(collection_from_value).collect()
}

fn track_to_value(track: &Track) -> Value {
    let links: Vec<(Option<&str>, &str)> =
        track.artist_links.iter().map(|link| (link.id.as_deref(), link.name.as_str())).collect();
    json!({
        "id": track.id,
        "title": track.title,
        "artists": track.artists,
        "artist_links": links,
        "album": track.album,
        "album_id": track.album_id,
        "duration": track.duration,
        "cover": track.cover,
    })
}

fn track_from_value(value: &Value) -> Option<Track> {
    let links: Vec<(Option<String>, String)> =
        serde_json::from_value(value.get("artist_links").cloned().unwrap_or_else(|| json!([]))).ok()?;
    Some(Track {
        id: value.get("id")?.as_str()?.to_owned(),
        title: value.get("title")?.as_str()?.to_owned(),
        artists: value.get("artists").and_then(Value::as_str).unwrap_or_default().to_owned(),
        artist_links: links.into_iter().map(|(id, name)| ArtistLink { id, name }).collect(),
        album: value.get("album").and_then(Value::as_str).map(str::to_owned),
        album_id: value.get("album_id").and_then(Value::as_str).map(str::to_owned),
        duration: value.get("duration").and_then(Value::as_u64).map(|value| value as u32),
        cover: value.get("cover").and_then(Value::as_str).map(str::to_owned),
    })
}

fn tracks_to_value(tracks: &[Track]) -> Value {
    Value::Array(tracks.iter().map(track_to_value).collect())
}

fn tracks_from_value(value: &Value) -> Option<Vec<Track>> {
    value.as_array()?.iter().map(track_from_value).collect()
}

fn artist_to_value(artist: &ArtistSummary) -> Value {
    json!({
        "id": artist.id,
        "name": artist.name,
        "cover": artist.cover,
        "subscribers": artist.subscribers,
    })
}

fn artist_from_value(value: &Value) -> Option<ArtistSummary> {
    Some(ArtistSummary {
        id: value.get("id")?.as_str()?.to_owned(),
        name: value.get("name")?.as_str()?.to_owned(),
        cover: value.get("cover").and_then(Value::as_str).map(str::to_owned),
        subscribers: value.get("subscribers").and_then(Value::as_u64),
    })
}

fn artists_to_value(artists: &[ArtistSummary]) -> Value {
    Value::Array(artists.iter().map(artist_to_value).collect())
}

fn artists_from_value(value: &Value) -> Option<Vec<ArtistSummary>> {
    value.as_array()?.iter().map(artist_from_value).collect()
}

fn library_to_value(data: &LibraryData) -> Value {
    json!({
        "playlists": collections_to_value(&data.playlists),
        "albums": collections_to_value(&data.albums),
        "songs": tracks_to_value(&data.songs),
        "artists": artists_to_value(&data.artists),
        "podcasts": collections_to_value(&data.podcasts),
        "upload_tracks": tracks_to_value(&data.upload_tracks),
        "upload_albums": collections_to_value(&data.upload_albums),
    })
}

fn library_from_value(value: &Value) -> Option<LibraryData> {
    let list = |key: &str| value.get(key).cloned().unwrap_or_else(|| json!([]));
    Some(LibraryData {
        playlists: collections_from_value(&list("playlists"))?,
        albums: collections_from_value(&list("albums"))?,
        songs: tracks_from_value(&list("songs"))?,
        artists: artists_from_value(&list("artists"))?,
        podcasts: collections_from_value(&list("podcasts"))?,
        upload_tracks: tracks_from_value(&list("upload_tracks"))?,
        upload_albums: collections_from_value(&list("upload_albums"))?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_row(browse_id: &str, page_type: &str, title: &str, subtitle: &str) -> Value {
        json!({
            "musicTwoRowItemRenderer": {
                "thumbnailRenderer": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                    { "url": "https://yt3.googleusercontent.com/cover=w226-h226-l90-rj", "width": 226, "height": 226 }
                ] } } },
                "title": { "runs": [{ "text": title }] },
                "subtitle": { "runs": [{ "text": subtitle }] },
                "navigationEndpoint": {
                    "browseEndpoint": {
                        "browseId": browse_id,
                        "browseEndpointContextSupportedConfigs": {
                            "browseEndpointContextMusicConfig": { "pageType": page_type }
                        }
                    }
                }
            }
        })
    }

    fn response_with(renderer: &str, body: Value) -> Value {
        json!({
            "contents": {
                "singleColumnBrowseResultsRenderer": {
                    "tabs": [{
                        "tabRenderer": {
                            "content": {
                                "sectionListRenderer": {
                                    "contents": [{ renderer: body }]
                                }
                            }
                        }
                    }]
                }
            }
        })
    }

    #[test]
    fn parses_podcast_grid_and_skips_the_add_podcast_item() {
        let add_podcast = json!({
            "musicTwoRowItemRenderer": {
                "title": { "runs": [{ "text": "Add podcast" }] },
                "navigationEndpoint": { "openPopupAction": { "popup": {} } }
            }
        });
        let show = two_row("VLPL_show", "MUSIC_PAGE_TYPE_PODCAST_SHOW", "Some Show", "Podcast • Channel");
        let response = response_with(
            "gridRenderer",
            json!({
                "items": [add_podcast, show],
                "continuations": [{ "nextContinuationData": { "continuation": "next" } }]
            }),
        );
        let podcasts = parse_podcast_grid(&response);
        assert_eq!(podcasts.len(), 1);
        assert_eq!(podcasts[0].id, "PL_show");
        assert_eq!(podcasts[0].title, "Some Show");
        assert_eq!(podcasts[0].subtitle, "Podcast • Channel");
        assert_eq!(podcasts[0].kind, CollectionKind::Playlist);
        assert_eq!(library_continuation(&response).as_deref(), Some("next"));
    }

    #[test]
    fn parses_album_and_playlist_two_row_items() {
        let album = parse_two_row_collection(&two_row(
            "VLMPREb_discovery",
            "MUSIC_PAGE_TYPE_ALBUM",
            "Discovery",
            "Daft Punk • 2001",
        ))
        .unwrap();
        assert_eq!(album.id, "MPREb_discovery");
        assert_eq!(album.kind, CollectionKind::Album);
        assert_eq!(album.cover.as_deref(), Some("https://yt3.googleusercontent.com/cover=w160-h160-l90-rj"));
        let playlist = parse_two_row_collection(&two_row(
            "VLPL_mix",
            "MUSIC_PAGE_TYPE_PLAYLIST",
            "Gym Hardstyle",
            "Playlist • hedi • 166 tracks",
        ))
        .unwrap();
        assert_eq!(playlist.id, "PL_mix");
        assert_eq!(playlist.kind, CollectionKind::Playlist);
    }

    #[test]
    fn parses_upload_tracks_from_shelf_and_continuation() {
        let item = json!({
            "musicResponsiveListItemRenderer": {
                "thumbnail": { "musicThumbnailRenderer": { "thumbnail": { "thumbnails": [
                    { "url": "https://lh3.googleusercontent.com/up=w60-h60-l90-rj", "width": 60, "height": 60 }
                ] } } },
                "flexColumns": [
                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Uploaded Song" }] } } },
                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                        { "text": "Some Artist", "navigationEndpoint": { "browseEndpoint": {
                            "browseId": "UC_artist",
                            "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": { "pageType": "MUSIC_PAGE_TYPE_ARTIST" } }
                        } } }
                    ] } } },
                    { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Uploaded Album" }] } } }
                ],
                "fixedColumns": [
                    { "musicResponsiveListItemFixedColumnRenderer": { "text": { "runs": [{ "text": "3:35" }] } } }
                ],
                "menu": { "menuRenderer": { "items": [{ "menuServiceItemRenderer": { "serviceEndpoint": {
                    "queueAddEndpoint": { "queueTarget": { "videoId": "vid_upload" } }
                } } }] } }
            }
        });
        let response = response_with("musicShelfRenderer", json!({ "contents": [item] }));
        let tracks = parse_upload_tracks(&response);
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].id, "vid_upload");
        assert_eq!(tracks[0].title, "Uploaded Song");
        assert_eq!(tracks[0].artists, "Some Artist");
        assert_eq!(tracks[0].album.as_deref(), Some("Uploaded Album"));
        assert_eq!(tracks[0].duration, Some(215));
        assert_eq!(tracks[0].artist_links[0].id.as_deref(), Some("UC_artist"));
        assert_eq!(tracks[0].cover.as_deref(), Some("https://lh3.googleusercontent.com/up=w160-h160-l90-rj"));

        let continuation = json!({
            "continuationContents": {
                "musicShelfContinuation": { "contents": [item] }
            }
        });
        assert_eq!(parse_upload_tracks(&continuation).len(), 1);
    }

    #[test]
    fn parses_upload_albums_from_grid() {
        let response = response_with(
            "gridRenderer",
            json!({ "items": [two_row("VLMPREb_upload", "MUSIC_PAGE_TYPE_ALBUM", "My Uploads", "Artist • 2020")] }),
        );
        let albums = parse_upload_albums(&response);
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].id, "MPREb_upload");
        assert_eq!(albums[0].kind, CollectionKind::Album);
    }

    #[test]
    fn empty_upload_response_parses_as_no_items() {
        let response = json!({
            "contents": { "singleColumnBrowseResultsRenderer": { "tabs": [{ "tabRenderer": {
                "content": { "sectionListRenderer": { "trackingParams": "x" } }
            } }] } }
        });
        assert!(parse_upload_tracks(&response).is_empty());
        assert!(parse_upload_albums(&response).is_empty());
        assert!(library_continuation(&response).is_none());
    }

    #[test]
    fn saved_playlist_sets_a_readable_subtitle_fallback() {
        let playlist: MusicPlaylistItem = serde_json::from_value(json!({
            "id": "PL_1",
            "name": "My Playlist",
            "thumbnail": [],
            "channel": null,
            "track_count": null,
            "from_ytm": false,
            "is_podcast": false
        }))
        .unwrap();
        assert_eq!(saved_playlist(playlist).subtitle, "Playlist");
    }

    #[test]
    fn cache_value_round_trips_every_section() {
        let data = LibraryData {
            playlists: vec![Collection {
                id: "PL_1".into(),
                kind: CollectionKind::Playlist,
                title: "Playlist".into(),
                subtitle: "3 songs".into(),
                cover: Some("https://example.test/p.jpg".into()),
            }],
            albums: vec![Collection {
                id: "MPREb_1".into(),
                kind: CollectionKind::Album,
                title: "Album".into(),
                subtitle: "Artist • 2020".into(),
                cover: None,
            }],
            songs: vec![Track {
                id: "v1".into(),
                title: "Song".into(),
                artists: "Artist".into(),
                artist_links: vec![ArtistLink { id: Some("UC1".into()), name: "Artist".into() }],
                album: Some("Album".into()),
                album_id: Some("MPREb_1".into()),
                duration: Some(200),
                cover: Some("https://example.test/c.jpg".into()),
            }],
            artists: vec![ArtistSummary {
                id: "UC1".into(),
                name: "Artist".into(),
                cover: None,
                subscribers: Some(1_000),
            }],
            podcasts: vec![Collection {
                id: "PL_pod".into(),
                kind: CollectionKind::Playlist,
                title: "Podcast".into(),
                subtitle: "Podcast".into(),
                cover: None,
            }],
            upload_tracks: vec![Track {
                id: "u1".into(),
                title: "Upload".into(),
                artists: "Artist".into(),
                artist_links: Vec::new(),
                album: None,
                album_id: None,
                duration: None,
                cover: None,
            }],
            upload_albums: Vec::new(),
        };
        let value = library_to_value(&data);
        let parsed = library_from_value(&value).unwrap();
        assert_eq!(parsed, data);
    }
}
