//! YouTube Music's home page, saved playlists and albums, and the tracks of collections.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::thread::sleep;
use std::time::Duration;

use rustypipe::client::{ClientType, RustyPipe, RustyPipeQuery};
use rustypipe::model::{AlbumItem, MusicPlaylistItem, TrackItem};
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::model::{COVER_PX, pick_cover, resize_googleusercontent};
use crate::stream::LruMap;
use crate::{ArtistLink, Error, Result, Track, paths};

const HOME_REQUESTS: usize = 3;
const TRACK_LIMIT: usize = 5_000;
const PLAYLIST_META_LIMIT: usize = 32;
const MAX_PLAYLIST_PAGES: usize = 200;
const SESSION_CONFIRM_DELAY: Duration = Duration::from_millis(600);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CollectionKind {
    Playlist,
    Album,
    Mix,
    Artist,
}

impl CollectionKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Playlist => "playlist",
            Self::Album => "album",
            Self::Mix => "mix",
            Self::Artist => "artist",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value {
            "playlist" => Some(Self::Playlist),
            "album" => Some(Self::Album),
            "mix" => Some(Self::Mix),
            "artist" => Some(Self::Artist),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Collection {
    pub id: String,
    pub kind: CollectionKind,
    pub title: String,
    pub subtitle: String,
    pub cover: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShelfItem {
    Track(Track),
    Collection(Collection),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shelf {
    pub title: String,
    pub items: Vec<ShelfItem>,
}

/// Playlist ownership and item `setVideoId`s, in loaded track order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlaylistMeta {
    pub owned: bool,
    pub set_video_ids: Vec<Option<String>>,
}

struct PlaylistMetaEntry {
    meta: PlaylistMeta,
    load: u64,
}

struct PlaylistMetaState {
    entries: LruMap<String, PlaylistMetaEntry>,
    loads: LruMap<String, u64>,
    next_load: u64,
}

impl PlaylistMetaState {
    fn new() -> Self {
        Self { entries: LruMap::new(PLAYLIST_META_LIMIT), loads: LruMap::new(PLAYLIST_META_LIMIT), next_load: 0 }
    }

    fn begin(&mut self, id: &str) -> u64 {
        self.next_load = self.next_load.wrapping_add(1);
        if self.next_load == 0 {
            self.next_load = 1;
        }
        let load = self.next_load;
        self.loads.insert(id.to_owned(), load);
        load
    }

    fn is_current(&mut self, id: &str, load: u64) -> bool {
        self.loads.get(&id.to_owned()).copied() == Some(load)
    }

    fn set(&mut self, id: &str, load: u64, meta: PlaylistMeta) {
        if self.is_current(id, load) {
            self.entries.insert(id.to_owned(), PlaylistMetaEntry { meta, load });
        }
    }

    fn extend(&mut self, id: &str, load: u64, ids: impl Iterator<Item = Option<String>>) {
        if !self.is_current(id, load) {
            return;
        }
        if let Some(entry) = self.entries.get_mut(&id.to_owned())
            && entry.load == load
        {
            entry.meta.set_video_ids.extend(ids);
        }
    }

    fn meta(&mut self, id: &str) -> Option<PlaylistMeta> {
        self.entries.get(&id.to_owned()).map(|entry| entry.meta.clone())
    }
}

/// Home shelves, saved collections and their tracks.
pub struct Discover {
    rt: Handle,
    rp: RustyPipe,
    cache_dir: PathBuf,
    playlist_meta: Mutex<PlaylistMetaState>,
}

impl Discover {
    pub(crate) fn new(rt: Handle, rp: RustyPipe, cache_dir: PathBuf) -> Self {
        Self { rt, rp, cache_dir, playlist_meta: Mutex::new(PlaylistMetaState::new()) }
    }

    /// Metadata from the latest playlist page load.
    pub fn playlist_meta(&self, id: &str) -> Option<PlaylistMeta> {
        self.playlist_meta.lock().ok()?.meta(id)
    }

    /// Home shelves; blocks on the network.
    pub fn home(&self) -> Result<Vec<Shelf>> {
        let mut shelves = Vec::new();
        let mut token = None;
        for request in 0..HOME_REQUESTS {
            let body = if request == 0 {
                json!({ "browseId": "FEmusic_home" })
            } else {
                let Some(next) = token.take() else { break };
                json!({ "continuation": next })
            };
            let raw = match self.browse(&body) {
                Ok(raw) => raw,
                Err(err) if request == 0 => return Err(err),
                Err(_) => break,
            };
            let mut response = match parse_json(&raw) {
                Ok(response) => response,
                Err(err) if request == 0 => return Err(err),
                Err(_) => break,
            };
            // Expired cookies get the signed-out home page; confirm before dropping the session.
            if request == 0
                && self.rp.query().auth_enabled(ClientType::DesktopMusic)
                && logged_in(&response) == Some(false)
            {
                response = self.confirm_signed_out(response)?;
            }
            let (page, next) = home_shelves(&response);
            shelves.extend(page);
            token = next;
        }
        if !shelves.is_empty() {
            self.write_cache(&self.home_file(), &shelves_to_value(&shelves));
        }
        Ok(shelves)
    }

    /// Cached home page, for instant first paint.
    pub fn cached_home(&self) -> Option<Vec<Shelf>> {
        let raw = fs::read_to_string(self.home_file()).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        shelves_from_value(&value)
    }

    /// Saved playlists and albums.
    pub fn saved_collections(&self) -> Result<Vec<Collection>> {
        let query = self.query();
        let mut playlists = self.rt.block_on(query.clone().authenticated().music_saved_playlists())?;
        self.rt.block_on(playlists.extend_all(&query))?;
        let mut albums = self.rt.block_on(query.clone().authenticated().music_saved_albums())?;
        self.rt.block_on(albums.extend_all(&query))?;

        let mut collections: Vec<Collection> = playlists.items.into_iter().map(saved_playlist).collect();
        collections.extend(albums.items.into_iter().map(saved_album));
        self.write_cache(&self.saved_file(), &collections_to_value(&collections));
        Ok(collections)
    }

    pub fn cached_saved_collections(&self) -> Option<Vec<Collection>> {
        let raw = fs::read_to_string(self.saved_file()).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        collections_from_value(&value)
    }

    /// Collection tracks, page by page, capped at 5,000.
    pub fn tracks(&self, collection: &Collection, on_page: impl FnMut(&[Track])) -> Result<()> {
        let mut on_page = on_page;
        match collection.kind {
            CollectionKind::Playlist => self.playlist_tracks(&collection.id, &mut on_page),
            CollectionKind::Album => self.album_tracks(&collection.id, &mut on_page),
            CollectionKind::Mix => self.mix_tracks(&collection.id, &mut on_page),
            CollectionKind::Artist => self.artist_tracks(&collection.id, &mut on_page),
        }
    }

    fn query(&self) -> RustyPipeQuery {
        let query = self.rp.query();
        if query.auth_enabled(ClientType::DesktopMusic) { query.authenticated() } else { query }
    }

    fn browse(&self, body: &Value) -> Result<String> {
        self.raw("browse", body)
    }

    fn raw(&self, endpoint: &str, body: &Value) -> Result<String> {
        let query = self.rp.query();
        let raw = if query.auth_enabled(ClientType::DesktopMusic) {
            self.rt.block_on(query.authenticated().raw(ClientType::DesktopMusic, endpoint, body))
        } else {
            self.rt.block_on(query.raw(ClientType::DesktopMusic, endpoint, body))
        };
        Ok(raw?)
    }

    /// A signed-out home response is checked again before the session is dropped.
    fn confirm_signed_out(&self, first: Value) -> Result<Value> {
        let mut probe = SessionProbe::default();
        probe.observe(logged_in(&first));
        eprintln!("ytm: home returned logged_in=0; checking again before signing out");
        sleep(SESSION_CONFIRM_DELAY);
        let retry = match self.browse(&json!({ "browseId": "FEmusic_home" })).and_then(|raw| parse_json(&raw)) {
            Ok(response) => response,
            Err(err) => {
                eprintln!("ytm: home retry failed: {err}; keeping session");
                return Err(Error::Action("could not confirm session state".into()));
            }
        };
        let state = logged_in(&retry);
        if state == Some(true) {
            eprintln!("ytm: home retry returned logged_in=1; session is still signed in");
            return Ok(retry);
        }
        if !probe.observe(state) {
            eprintln!("ytm: home retry returned {}; keeping session", describe_logged_in(state));
            return Err(Error::Action("could not confirm session state".into()));
        }
        eprintln!("ytm: home retry also returned logged_in=0; checking account menu");
        match self.account_logged_in() {
            Some(false) => {
                eprintln!("ytm: account menu returned logged_in=0; session expired");
                Err(Error::SessionExpired)
            }
            Some(true) => {
                eprintln!("ytm: account menu returned logged_in=1; keeping session");
                Err(Error::Action("session state was inconsistent".into()))
            }
            None => {
                eprintln!("ytm: account menu returned no logged_in value; keeping session");
                Err(Error::Action("could not confirm session state".into()))
            }
        }
    }

    fn account_logged_in(&self) -> Option<bool> {
        let raw = match self.raw("account/account_menu", &json!({})) {
            Ok(raw) => raw,
            Err(err) => {
                eprintln!("ytm: account menu check failed: {err}");
                return None;
            }
        };
        match parse_json(&raw) {
            Ok(response) => logged_in(&response),
            Err(err) => {
                eprintln!("ytm: account menu response could not be parsed: {err}");
                None
            }
        }
    }

    fn playlist_tracks(&self, id: &str, on_page: &mut dyn FnMut(&[Track])) -> Result<()> {
        if self.playlist_browse_tracks(id, on_page)? {
            return Ok(());
        }
        let query = self.query();
        let mut seen = 0usize;
        let mut playlist = self.rt.block_on(query.music_playlist(id))?;
        emit_track_items(&playlist.tracks.items, &mut seen, on_page);
        while seen < TRACK_LIMIT && playlist.tracks.ctoken.is_some() {
            let before = playlist.tracks.items.len();
            if !self.rt.block_on(playlist.tracks.extend(&query))? {
                break;
            }
            if playlist.tracks.items.len() <= before {
                break;
            }
            emit_track_items(&playlist.tracks.items[before..], &mut seen, on_page);
        }
        Ok(())
    }

    fn mix_tracks(&self, id: &str, on_page: &mut dyn FnMut(&[Track])) -> Result<()> {
        if self.playlist_browse_tracks(id, on_page)? {
            return Ok(());
        }
        let query = self.query();
        let mut seen = 0usize;
        let mut radio = self.rt.block_on(query.music_radio(id))?;
        emit_track_items(&radio.items, &mut seen, on_page);
        while seen < TRACK_LIMIT && radio.ctoken.is_some() {
            let before = radio.items.len();
            if !self.rt.block_on(radio.extend(&query))? {
                break;
            }
            if radio.items.len() <= before {
                break;
            }
            emit_track_items(&radio.items[before..], &mut seen, on_page);
        }
        Ok(())
    }

    /// Parses the playlist page directly: rustypipe rejects newer editable playlists and retries.
    /// Returns false without a track shelf, so mixes can fall back to radio.
    fn playlist_browse_tracks(&self, id: &str, on_page: &mut dyn FnMut(&[Track])) -> Result<bool> {
        let load = self.begin_playlist_load(id);
        let mut seen = 0usize;
        let mut response = parse_json(&self.browse(&json!({ "browseId": format!("VL{id}") }))?)?;
        let mut found = false;
        let mut first = true;
        let mut pages = 1usize;
        let mut tokens_seen = HashSet::new();
        loop {
            if first {
                first = false;
                let meta = PlaylistMeta { owned: playlist_owned_response(&response), set_video_ids: Vec::new() };
                if let Ok(mut state) = self.playlist_meta.lock() {
                    state.set(id, load, meta);
                }
            }
            let Some(shelf) = find_track_shelf(&response) else {
                return Ok(found);
            };
            found = true;
            let entries = shelf_entries(shelf);
            let tracks: Vec<Track> = entries.iter().map(|(track, _)| track.clone()).collect();
            let before = seen;
            emit_tracks(&tracks, &mut seen, on_page);
            let emitted = seen - before;
            if emitted == 0 {
                return Ok(found);
            }
            if let Ok(mut state) = self.playlist_meta.lock() {
                state.extend(id, load, entries.into_iter().take(emitted).map(|(_, set_id)| set_id));
            }
            let Some(token) = continuation_token(shelf) else {
                return Ok(true);
            };
            if !next_page_allowed(seen, pages, &token, &mut tokens_seen) {
                return Ok(true);
            }
            pages += 1;
            response = parse_json(&self.browse(&json!({ "continuation": token }))?)?;
        }
    }

    fn begin_playlist_load(&self, id: &str) -> u64 {
        match self.playlist_meta.lock() {
            Ok(mut state) => state.begin(id),
            Err(_) => 0,
        }
    }

    fn album_tracks(&self, id: &str, on_page: &mut dyn FnMut(&[Track])) -> Result<()> {
        let album = self.rt.block_on(self.query().music_album(id))?;
        let mut seen = 0usize;
        emit_track_items(&album.tracks, &mut seen, on_page);
        Ok(())
    }

    fn artist_tracks(&self, id: &str, on_page: &mut dyn FnMut(&[Track])) -> Result<()> {
        let artist = self.rt.block_on(self.query().music_artist(id, false))?;
        let mut seen = 0usize;
        emit_track_items(&artist.tracks, &mut seen, on_page);
        Ok(())
    }

    fn home_file(&self) -> PathBuf {
        self.cache_dir.join("home.json")
    }

    fn saved_file(&self) -> PathBuf {
        self.cache_dir.join("saved_collections.json")
    }

    fn write_cache(&self, path: &Path, value: &Value) {
        let result = (|| -> Result<()> {
            paths::ensure_private_dir(&self.cache_dir)?;
            let raw = serde_json::to_string(value)
                .map_err(|err| Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err)))?;
            paths::write_private(path, &raw)
        })();
        if let Err(err) = result {
            eprintln!("ytm: write {}: {err}", path.display());
        }
    }
}

fn parse_json(raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|err| Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err)))
}

fn saved_playlist(item: MusicPlaylistItem) -> Collection {
    let subtitle = if let Some(count) = item.track_count {
        format!("{count} songs")
    } else if let Some(channel) = &item.channel {
        channel.name.clone()
    } else if item.from_ytm {
        "Auto playlist".to_owned()
    } else {
        String::new()
    };
    Collection {
        kind: if is_mix_id(&item.id) { CollectionKind::Mix } else { CollectionKind::Playlist },
        cover: pick_cover(&item.thumbnail),
        id: item.id,
        title: item.name,
        subtitle,
    }
}

fn saved_album(item: AlbumItem) -> Collection {
    let artists = item.artists.iter().map(|artist| artist.name.as_str()).collect::<Vec<_>>().join(", ");
    let subtitle = match item.year {
        Some(year) if !artists.is_empty() => format!("{artists} • {year}"),
        Some(year) => year.to_string(),
        None => artists,
    };
    Collection { cover: pick_cover(&item.cover), id: item.id, kind: CollectionKind::Album, title: item.name, subtitle }
}

fn emit_track_items(items: &[TrackItem], seen: &mut usize, on_page: &mut dyn FnMut(&[Track])) {
    if *seen >= TRACK_LIMIT || items.is_empty() {
        return;
    }
    let take = (TRACK_LIMIT - *seen).min(items.len());
    let tracks: Vec<Track> = items[..take].iter().cloned().map(Track::from).collect();
    *seen += take;
    on_page(&tracks);
}

fn emit_tracks(items: &[Track], seen: &mut usize, on_page: &mut dyn FnMut(&[Track])) {
    if *seen >= TRACK_LIMIT || items.is_empty() {
        return;
    }
    let take = (TRACK_LIMIT - *seen).min(items.len());
    *seen += take;
    on_page(&items[..take]);
}

fn describe_logged_in(state: Option<bool>) -> &'static str {
    match state {
        Some(true) => "logged_in=1",
        Some(false) => "logged_in=0",
        None => "no logged_in value",
    }
}

/// Two consecutive signed-out probes confirm expiry; a signed-in or missing probe clears suspicion.
#[derive(Debug, Default)]
struct SessionProbe {
    signed_out_probes: u8,
}

impl SessionProbe {
    fn observe(&mut self, state: Option<bool>) -> bool {
        if state == Some(false) {
            self.signed_out_probes = self.signed_out_probes.saturating_add(1);
        } else {
            self.signed_out_probes = 0;
        }
        self.signed_out_probes >= 2
    }
}

/// What YouTube's feedback tracking says about the request's session.
fn logged_in(response: &Value) -> Option<bool> {
    let services = response.pointer("/responseContext/serviceTrackingParams")?.as_array()?;
    services
        .iter()
        .filter_map(|service| service.get("params")?.as_array())
        .flatten()
        .find(|param| param.get("key").and_then(Value::as_str) == Some("logged_in"))
        .and_then(|param| param.get("value")?.as_str())
        .map(|value| value == "1")
}

fn home_shelves(response: &Value) -> (Vec<Shelf>, Option<String>) {
    let section_list = response
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer")
        .or_else(|| response.pointer("/continuationContents/sectionListContinuation"));
    let Some(section_list) = section_list else {
        return (Vec::new(), None);
    };
    let shelves = section_list
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(parse_section)
        .collect();
    (shelves, continuation_token(section_list))
}

fn parse_section(section: &Value) -> Option<Shelf> {
    let (renderer, body) = section.as_object()?.iter().next()?;
    if !matches!(
        renderer.as_str(),
        "musicCarouselShelfRenderer" | "musicImmersiveCarouselShelfRenderer" | "musicShelfRenderer"
    ) {
        return None;
    }
    let title = shelf_title(body);
    let items = body.get("contents").and_then(Value::as_array)?.iter().filter_map(parse_shelf_item).collect::<Vec<_>>();
    if title.is_empty() || items.is_empty() {
        return None;
    }
    Some(Shelf { title, items })
}

fn shelf_title(body: &Value) -> String {
    if let Some(header) = body.get("header").and_then(Value::as_object).and_then(|header| header.values().next()) {
        let title = header.get("title").map(text_runs).unwrap_or_default();
        if !title.is_empty() {
            return title;
        }
    }
    body.get("title").map(text_runs).unwrap_or_default()
}

fn next_page_allowed(seen: usize, pages: usize, token: &str, tokens_seen: &mut HashSet<String>) -> bool {
    seen < TRACK_LIMIT && pages < MAX_PLAYLIST_PAGES && tokens_seen.insert(token.to_owned())
}

fn continuation_token(container: &Value) -> Option<String> {
    container.get("continuations")?.as_array()?.iter().find_map(|entry| {
        entry
            .pointer("/nextContinuationData/continuation")
            .or_else(|| entry.pointer("/continuationCommand/token"))
            .and_then(Value::as_str)
            .map(str::to_owned)
    })
}

fn parse_shelf_item(item: &Value) -> Option<ShelfItem> {
    let (renderer, body) = item.as_object()?.iter().next()?;
    match renderer.as_str() {
        "musicTwoRowItemRenderer" => parse_two_row(body),
        "musicResponsiveListItemRenderer" => parse_responsive_track(body).map(ShelfItem::Track),
        _ => None,
    }
}

fn parse_two_row(item: &Value) -> Option<ShelfItem> {
    let endpoint = item.get("navigationEndpoint").filter(|value| value.is_object()).or_else(|| {
        item.pointer("/title/runs")
            .and_then(Value::as_array)
            .and_then(|runs| runs.iter().find_map(|run| run.get("navigationEndpoint")))
    })?;
    if let Some(video_id) = endpoint.pointer("/watchEndpoint/videoId").and_then(Value::as_str) {
        return parse_two_row_track(item, video_id).map(ShelfItem::Track);
    }
    if let Some(playlist_id) = endpoint.pointer("/watchPlaylistEndpoint/playlistId").and_then(Value::as_str) {
        return Some(ShelfItem::Collection(two_row_collection(item, playlist_id, CollectionKind::Mix)));
    }
    let browse = endpoint.get("browseEndpoint")?;
    let browse_id = browse.get("browseId")?.as_str()?;
    let page_type = browse
        .pointer("/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
        .and_then(Value::as_str);
    let id = strip_playlist_prefix(browse_id);
    let kind = collection_kind(page_type, id)?;
    Some(ShelfItem::Collection(two_row_collection(item, id, kind)))
}

fn two_row_collection(item: &Value, id: &str, kind: CollectionKind) -> Collection {
    Collection {
        subtitle: item.get("subtitle").map(text_runs).unwrap_or_default().trim().to_owned(),
        cover: cover_from_item(item),
        id: id.to_owned(),
        kind,
        title: item.get("title").map(text_runs).unwrap_or_default(),
    }
}

fn parse_two_row_track(item: &Value, video_id: &str) -> Option<Track> {
    let title = item.get("title").map(text_runs)?;
    if title.is_empty() {
        return None;
    }
    let subtitle = item.get("subtitle").map(text_runs).unwrap_or_default();
    let segments = subtitle.split('•').collect::<Vec<_>>();
    let (artists, album, duration) = parse_meta_segments(&segments);
    let (artist_links, album_id) = item
        .pointer("/subtitle/runs")
        .and_then(Value::as_array)
        .map_or((Vec::new(), None), |runs| links_from_runs(runs));
    Some(Track {
        id: video_id.to_owned(),
        title,
        artists,
        artist_links,
        album,
        album_id,
        duration,
        cover: cover_from_item(item),
    })
}

fn parse_responsive_track(item: &Value) -> Option<Track> {
    let id = responsive_video_id(item)?;
    let mut columns = flex_texts(item);
    let title = columns.first()?.trim().to_owned();
    if title.is_empty() {
        return None;
    }
    columns.extend(fixed_texts(item));
    let segments = columns.iter().skip(1).flat_map(|column| column.split('•')).collect::<Vec<_>>();
    let (artists, album, duration) = parse_meta_segments(&segments);
    let (artist_links, album_id) = links_from_columns(item);
    Some(Track {
        id: id.to_owned(),
        title,
        artists,
        artist_links,
        album,
        album_id,
        duration,
        cover: cover_from_item(item),
    })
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
        let (column_artists, column_album) = links_from_runs(runs);
        for link in column_artists {
            if !artists.iter().any(|existing: &ArtistLink| existing.name == link.name) {
                artists.push(link);
            }
        }
        if album_id.is_none() {
            album_id = column_album;
        }
    }
    (artists, album_id)
}

fn links_from_runs(runs: &[Value]) -> (Vec<ArtistLink>, Option<String>) {
    let mut artists = Vec::new();
    let mut album_id = None;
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
            Some("MUSIC_PAGE_TYPE_ALBUM") if album_id.is_none() => {
                album_id = Some(id.to_owned());
            }
            _ => {}
        }
    }
    (artists, album_id)
}

fn responsive_video_id(item: &Value) -> Option<&str> {
    item.pointer("/playlistItemData/videoId")
        .and_then(Value::as_str)
        .or_else(|| {
            item.pointer("/overlay/musicItemThumbnailOverlayRenderer/content/musicPlayButtonRenderer/playNavigationEndpoint/watchEndpoint/videoId")
                .and_then(Value::as_str)
        })
        .or_else(|| {
            item.pointer("/flexColumns/0/musicResponsiveListItemFlexColumnRenderer/text/runs")
                .and_then(Value::as_array)
                .and_then(|runs| {
                    runs.iter().find_map(|run| {
                        run.pointer("/navigationEndpoint/watchEndpoint/videoId").and_then(Value::as_str)
                    })
                })
        })
}

fn text_runs(value: &Value) -> String {
    if let Some(runs) = value.get("runs").and_then(Value::as_array) {
        return runs.iter().filter_map(|run| run.get("text").and_then(Value::as_str)).collect::<String>();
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
    pick_cover_value(thumbs)
}

fn pick_cover_value(thumbs: &[Value]) -> Option<String> {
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

fn strip_playlist_prefix(browse_id: &str) -> &str {
    browse_id.strip_prefix("VL").unwrap_or(browse_id)
}

fn is_mix_id(id: &str) -> bool {
    id.starts_with("RD")
}

fn collection_kind(page_type: Option<&str>, id: &str) -> Option<CollectionKind> {
    match page_type {
        Some("MUSIC_PAGE_TYPE_ALBUM") => Some(CollectionKind::Album),
        Some("MUSIC_PAGE_TYPE_PLAYLIST") => Some(mix_or_playlist(id)),
        Some("MUSIC_PAGE_TYPE_ARTIST") => Some(CollectionKind::Artist),
        Some(_) => None,
        None if id.starts_with("MPREb") => Some(CollectionKind::Album),
        None if id.starts_with("UC") => Some(CollectionKind::Artist),
        None if !id.is_empty() => Some(mix_or_playlist(id)),
        None => None,
    }
}

fn mix_or_playlist(id: &str) -> CollectionKind {
    if is_mix_id(id) { CollectionKind::Mix } else { CollectionKind::Playlist }
}

fn find_track_shelf(response: &Value) -> Option<&Value> {
    if let Some(continuation) = response.get("continuationContents") {
        if let Some(shelf) =
            continuation.get("musicPlaylistShelfContinuation").or_else(|| continuation.get("musicShelfContinuation"))
        {
            return Some(shelf);
        }
        if let Some(sections) = continuation.pointer("/sectionListContinuation/contents").and_then(Value::as_array)
            && let Some(shelf) = sections.iter().find_map(section_shelf)
        {
            return Some(shelf);
        }
    }
    let section_lists = [
        response.pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer"),
        response.pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer"),
        response.pointer("/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer"),
    ];
    for section_list in section_lists.into_iter().flatten() {
        let shelf = section_list
            .get("contents")
            .and_then(Value::as_array)
            .and_then(|sections| sections.iter().find_map(section_shelf));
        if shelf.is_some() {
            return shelf;
        }
    }
    None
}

fn section_shelf(section: &Value) -> Option<&Value> {
    section.get("musicPlaylistShelfRenderer").or_else(|| section.get("musicShelfRenderer"))
}

fn shelf_entries(shelf: &Value) -> Vec<(Track, Option<String>)> {
    shelf
        .get("contents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| {
            let (renderer, body) = item.as_object()?.iter().next()?;
            if renderer != "musicResponsiveListItemRenderer" {
                return None;
            }
            Some((parse_responsive_track(body)?, set_video_id_from_item(body)))
        })
        .collect()
}

fn set_video_id_from_item(item: &Value) -> Option<String> {
    let entries = item.pointer("/menu/menuRenderer/items")?.as_array()?;
    for entry in entries {
        let Some(actions) = entry
            .pointer("/menuServiceItemRenderer/serviceEndpoint/playlistEditEndpoint/actions")
            .and_then(Value::as_array)
        else {
            continue;
        };
        for action in actions {
            if let Some(set_video_id) = action.get("setVideoId").and_then(Value::as_str) {
                return Some(set_video_id.to_owned());
            }
        }
    }
    None
}

fn playlist_owned_response(response: &Value) -> bool {
    let lists = [
        response.pointer("/contents/twoColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer"),
        response.pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer"),
    ];
    lists.into_iter().flatten().any(|list| {
        list.get("contents").and_then(Value::as_array).is_some_and(|sections| {
            sections.iter().any(|section| section.get("musicEditablePlaylistDetailHeaderRenderer").is_some())
        })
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
            "artist_links": track
                .artist_links
                .iter()
                .map(|link| json!({ "id": &link.id, "name": &link.name }))
                .collect::<Vec<_>>(),
            "album": &track.album,
            "album_id": &track.album_id,
            "duration": track.duration,
            "cover": &track.cover,
        }),
        ShelfItem::Collection(collection) => {
            let mut value = collection_to_value(collection);
            if let Some(object) = value.as_object_mut() {
                object.insert("type".to_owned(), Value::String("collection".to_owned()));
            }
            value
        }
    }
}

fn shelves_from_value(value: &Value) -> Option<Vec<Shelf>> {
    let entries = value.as_array()?;
    let mut shelves = Vec::new();
    for entry in entries {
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
                    Some(ArtistLink {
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
        "collection" => Some(ShelfItem::Collection(collection_from_value(value)?)),
        _ => None,
    }
}

fn collections_to_value(collections: &[Collection]) -> Value {
    Value::Array(collections.iter().map(collection_to_value).collect())
}

fn collection_to_value(collection: &Collection) -> Value {
    json!({
        "id": &collection.id,
        "kind": collection.kind.as_str(),
        "title": &collection.title,
        "subtitle": &collection.subtitle,
        "cover": &collection.cover,
    })
}

fn collections_from_value(value: &Value) -> Option<Vec<Collection>> {
    value.as_array()?.iter().map(collection_from_value).collect::<Option<Vec<_>>>()
}

fn collection_from_value(value: &Value) -> Option<Collection> {
    Some(Collection {
        id: value.get("id")?.as_str()?.to_owned(),
        kind: CollectionKind::parse(value.get("kind")?.as_str()?)?,
        title: value.get("title")?.as_str()?.to_owned(),
        subtitle: value.get("subtitle").and_then(Value::as_str).unwrap_or_default().to_owned(),
        cover: value.get("cover").and_then(Value::as_str).map(str::to_owned),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_session_state_from_feedback_tracking() {
        let response = |value: &str| {
            json!({ "responseContext": { "serviceTrackingParams": [
                { "service": "CSI", "params": [{ "key": "c", "value": "WEB_REMIX" }] },
                { "service": "GFEEDBACK", "params": [{ "key": "logged_in", "value": value }] }
            ]}})
        };
        assert_eq!(logged_in(&response("1")), Some(true));
        assert_eq!(logged_in(&response("0")), Some(false));
        assert_eq!(logged_in(&json!({})), None);
    }

    #[test]
    fn one_signed_out_probe_does_not_expire_the_session() {
        let mut probe = SessionProbe::default();
        assert!(!probe.observe(Some(false)));
    }

    #[test]
    fn two_signed_out_probes_confirm_expiry() {
        let mut probe = SessionProbe::default();
        assert!(!probe.observe(Some(false)));
        assert!(probe.observe(Some(false)));
    }

    #[test]
    fn a_signed_in_or_missing_probe_clears_suspicion() {
        let mut probe = SessionProbe::default();
        assert!(!probe.observe(Some(false)));
        assert!(!probe.observe(Some(true)));
        assert!(!probe.observe(Some(false)));
        assert!(!probe.observe(None));
        assert!(!probe.observe(Some(false)));
    }

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../tests/fixtures/home.json")).unwrap()
    }

    #[test]
    fn parses_home_fixture() {
        let (shelves, next) = home_shelves(&fixture());
        assert_eq!(shelves.len(), 3);
        assert_eq!(shelves[0].title, "Listen again");
        assert_eq!(shelves[1].title, "Mixed for you");
        assert_eq!(shelves[2].title, "Recaps");
        assert!(next.is_some());

        match &shelves[0].items[0] {
            ShelfItem::Collection(collection) => {
                assert_eq!(collection.kind, CollectionKind::Mix);
                assert_eq!(collection.id, "RDTMAK5uy_kset8DisdE7LSD4TNjEVvrKRTmG7a56sY");
                assert_eq!(collection.title, "My Supermix");
                assert_eq!(collection.subtitle, "Bow Wow, Wild Cherry, Lotus Juice, Future");
                assert!(collection.cover.is_some());
            }
            other => panic!("expected a mix collection, got {other:?}"),
        }

        let liked = shelves[0]
            .items
            .iter()
            .find_map(|item| match item {
                ShelfItem::Collection(collection) if collection.title == "Liked Music" => Some(collection),
                _ => None,
            })
            .unwrap();
        assert_eq!(liked.id, "LM");
        assert_eq!(liked.kind, CollectionKind::Playlist);

        let track = shelves[0]
            .items
            .iter()
            .find_map(|item| match item {
                ShelfItem::Track(track) if track.id == "zzU1kQs3VbM" => Some(track),
                _ => None,
            })
            .unwrap();
        assert_eq!(track.title, "It Aint Over Til The Fat Lady Turns Into Pixels");
        assert_eq!(track.artists, "Spongebob Squarewave");
        assert_eq!(track.album, None);
        assert_eq!(
            track.cover.as_deref(),
            Some(
                "https://yt3.googleusercontent.com/Rb8poyPAvKNB2oKUqcHoeCUutlJSKESgfRJq8teZRZIhtVX9MF40SRrnqT-4gXfJyqEzp1IIRupn1KmjUg=w160-h160-l90-rj"
            )
        );

        let album = shelves[0]
            .items
            .iter()
            .find_map(|item| match item {
                ShelfItem::Collection(collection) if collection.kind == CollectionKind::Album => Some(collection),
                _ => None,
            })
            .unwrap();
        assert_eq!(album.id, "MPREb_wMsnfDUfgrY");
        assert_eq!(album.title, "Grand Theft Auto VI: The Album (Deluxe Edition)");
    }

    #[test]
    fn parses_home_continuation() {
        let response = json!({
            "continuationContents": {
                "sectionListContinuation": {
                    "contents": [{
                        "musicCarouselShelfRenderer": {
                            "header": {
                                "musicCarouselShelfBasicHeaderRenderer": {
                                    "title": { "runs": [{ "text": "Quick picks" }] }
                                }
                            },
                            "contents": [
                                {
                                    "musicResponsiveListItemRenderer": {
                                        "playlistItemData": { "videoId": "vid1" },
                                        "thumbnail": {
                                            "musicThumbnailRenderer": {
                                                "thumbnail": {
                                                    "thumbnails": [{
                                                        "url": "https://lh3.googleusercontent.com/abc=w60-h60-l90-rj",
                                                        "width": 60,
                                                        "height": 60
                                                    }]
                                                }
                                            }
                                        },
                                        "flexColumns": [
                                            {
                                                "musicResponsiveListItemFlexColumnRenderer": {
                                                    "text": { "runs": [{ "text": "Song A" }] }
                                                }
                                            },
                                            {
                                                "musicResponsiveListItemFlexColumnRenderer": {
                                                    "text": {
                                                        "runs": [
                                                            { "text": "Artist A" },
                                                            { "text": " • " },
                                                            { "text": "Album A" },
                                                            { "text": " • " },
                                                            { "text": "3:35" }
                                                        ]
                                                    }
                                                }
                                            }
                                        ]
                                    }
                                },
                                { "musicUnknownRenderer": {} }
                            ]
                        }
                    }],
                    "continuations": [{
                        "nextContinuationData": { "continuation": "next-token" }
                    }]
                }
            }
        });
        let (shelves, next) = home_shelves(&response);
        assert_eq!(shelves.len(), 1);
        assert_eq!(shelves[0].title, "Quick picks");
        assert_eq!(shelves[0].items.len(), 1);
        match &shelves[0].items[0] {
            ShelfItem::Track(track) => {
                assert_eq!(track.id, "vid1");
                assert_eq!(track.title, "Song A");
                assert_eq!(track.artists, "Artist A");
                assert_eq!(track.album.as_deref(), Some("Album A"));
                assert_eq!(track.duration, Some(215));
                assert_eq!(track.cover.as_deref(), Some("https://lh3.googleusercontent.com/abc=w160-h160-l90-rj"));
            }
            other => panic!("expected a track, got {other:?}"),
        }
        assert_eq!(next.as_deref(), Some("next-token"));
    }

    #[test]
    fn strips_playlist_prefix_and_classifies_collections() {
        assert_eq!(strip_playlist_prefix("VLPL123"), "PL123");
        assert_eq!(strip_playlist_prefix("VLLM"), "LM");
        assert_eq!(strip_playlist_prefix("VLRDTMAKabc"), "RDTMAKabc");
        assert_eq!(strip_playlist_prefix("MPREb_x"), "MPREb_x");
        assert_eq!(collection_kind(Some("MUSIC_PAGE_TYPE_ALBUM"), "MPREb_x"), Some(CollectionKind::Album));
        assert_eq!(collection_kind(Some("MUSIC_PAGE_TYPE_PLAYLIST"), "PLx"), Some(CollectionKind::Playlist));
        assert_eq!(collection_kind(Some("MUSIC_PAGE_TYPE_PLAYLIST"), "RDTMAKx"), Some(CollectionKind::Mix));
        assert_eq!(collection_kind(Some("MUSIC_PAGE_TYPE_ARTIST"), "UCx"), Some(CollectionKind::Artist));
        assert_eq!(collection_kind(Some("MUSIC_PAGE_TYPE_USER_CHANNEL"), "UCx"), None);
    }

    #[test]
    fn caches_shelves_and_collections_as_json() {
        let (shelves, _) = home_shelves(&fixture());
        let encoded = shelves_to_value(&shelves);
        assert_eq!(shelves_from_value(&encoded).unwrap(), shelves);

        let collections = vec![
            Collection {
                id: "PL1".into(),
                kind: CollectionKind::Playlist,
                title: "One".into(),
                subtitle: "2 songs".into(),
                cover: Some("https://example.com/a".into()),
            },
            Collection {
                id: "MPREb_1".into(),
                kind: CollectionKind::Album,
                title: "Two".into(),
                subtitle: "Artist".into(),
                cover: None,
            },
        ];
        let encoded = collections_to_value(&collections);
        assert_eq!(collections_from_value(&encoded).unwrap(), collections);
    }

    #[test]
    fn extracts_artist_and_album_links_from_responsive_runs() {
        let item = json!({
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "One More Time" }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [
                    { "text": "Daft Punk", "navigationEndpoint": { "browseEndpoint": {
                        "browseId": "UC1",
                        "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
                            "pageType": "MUSIC_PAGE_TYPE_ARTIST"
                        } }
                    } } },
                    { "text": " • " },
                    { "text": "Discovery", "navigationEndpoint": { "browseEndpoint": {
                        "browseId": "MPREb_discovery",
                        "browseEndpointContextSupportedConfigs": { "browseEndpointContextMusicConfig": {
                            "pageType": "MUSIC_PAGE_TYPE_ALBUM"
                        } }
                    } } },
                    { "text": " • " },
                    { "text": "5:20" }
                ] } } }
            ]
        });
        let (artists, album_id) = links_from_columns(&item);
        assert_eq!(artists.len(), 1);
        assert_eq!(artists[0].id.as_deref(), Some("UC1"));
        assert_eq!(artists[0].name, "Daft Punk");
        assert_eq!(album_id.as_deref(), Some("MPREb_discovery"));
    }

    #[test]
    fn extracts_set_video_id_from_playlist_item_menu() {
        let item = json!({
            "playlistItemData": { "videoId": "vid1" },
            "flexColumns": [
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Song" }] } } },
                { "musicResponsiveListItemFlexColumnRenderer": { "text": { "runs": [{ "text": "Artist" }] } } }
            ],
            "menu": { "menuRenderer": { "items": [
                { "menuNavigationItemRenderer": { "text": { "runs": [{ "text": "Other" }] } } },
                { "menuServiceItemRenderer": { "serviceEndpoint": {
                    "playlistEditEndpoint": { "actions": [{
                        "action": "ACTION_REMOVE_VIDEO",
                        "setVideoId": "SET-123",
                        "removedVideoId": "vid1"
                    }] }
                } } }
            ] } }
        });
        assert_eq!(set_video_id_from_item(&item).as_deref(), Some("SET-123"));
        let without_menu = json!({ "playlistItemData": { "videoId": "vid2" } });
        assert_eq!(set_video_id_from_item(&without_menu), None);
    }

    #[test]
    fn detects_an_editable_playlist_header_as_owned() {
        let owned = json!({
            "contents": { "twoColumnBrowseResultsRenderer": { "tabs": [{ "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [{
                    "musicEditablePlaylistDetailHeaderRenderer": { "header": {} }
                }] }
            } } }] } }
        });
        assert!(playlist_owned_response(&owned));
        let other = json!({
            "contents": { "twoColumnBrowseResultsRenderer": { "tabs": [{ "tabRenderer": { "content": {
                "sectionListRenderer": { "contents": [{
                    "musicResponsiveHeaderRenderer": { "title": {} }
                }] }
            } } }] } }
        });
        assert!(!playlist_owned_response(&other));
    }

    #[test]
    fn playlist_continuation_stops_on_repeated_tokens_and_page_limit() {
        let mut seen_tokens = HashSet::new();
        assert!(next_page_allowed(0, 1, "first", &mut seen_tokens));
        assert!(!next_page_allowed(0, 2, "first", &mut seen_tokens));
        assert!(next_page_allowed(0, 2, "second", &mut seen_tokens));
        assert!(!next_page_allowed(0, MAX_PLAYLIST_PAGES, "third", &mut seen_tokens));
        assert!(!next_page_allowed(TRACK_LIMIT, 1, "fourth", &mut seen_tokens));
    }

    #[test]
    fn stale_playlist_loads_do_not_overwrite_newer_metadata() {
        let mut state = PlaylistMetaState::new();
        let old = state.begin("pl");
        let fresh = state.begin("pl");
        state.set("pl", old, PlaylistMeta { owned: true, set_video_ids: vec![Some("old".into())] });
        assert!(state.meta("pl").is_none(), "stale first page is ignored");
        state.set("pl", fresh, PlaylistMeta { owned: true, set_video_ids: vec![Some("new".into())] });
        state.extend("pl", old, [Some("stale".into())].into_iter());
        assert_eq!(state.meta("pl").unwrap().set_video_ids, [Some("new".into())]);
        state.extend("pl", fresh, [Some("next".into())].into_iter());
        assert_eq!(state.meta("pl").unwrap().set_video_ids, [Some("new".into()), Some("next".into())]);
    }

    #[test]
    fn playlist_metadata_cache_is_bounded() {
        let mut state = PlaylistMetaState::new();
        for i in 0..100 {
            let id = format!("pl{i}");
            let load = state.begin(&id);
            state.set(&id, load, PlaylistMeta { owned: false, set_video_ids: Vec::new() });
        }
        assert_eq!(state.entries.len(), PLAYLIST_META_LIMIT);
        assert!(state.meta("pl0").is_none());
        assert!(state.meta("pl99").is_some());
    }
}
