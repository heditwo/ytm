//! MPRIS over D-Bus, as `org.mpris.MediaPlayer2.ytm`.
//!
//! The zbus blocking connection and the service loop run on a thread of their own. App calls send
//! updates to that thread, which changes the shared state and emits `PropertiesChanged`; the
//! D-Bus interfaces read that same state and send commands back through the callback.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Instant;

use zbus::blocking::Connection;
use zbus::interface;
use zbus::zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value};

use super::{CommandHandler, MediaCommand, NowPlaying, PlaybackState};
use crate::settings::RepeatMode;
use crate::{Error, Result};

const DBUS_NAME: &str = "org.mpris.MediaPlayer2.ytm";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const ART_PX: u32 = 512;

/// A jump at least this large while the playback status stays the same is a seek.
const POSITION_JUMP_SECONDS: f64 = 0.25;

pub(super) struct Controls {
    tx: Sender<WorkerMsg>,
    thread: Option<JoinHandle<()>>,
}

impl Controls {
    pub(super) fn new(on_command: CommandHandler) -> Result<Self> {
        let state = Arc::new(Mutex::new(State::default()));
        let (tx, rx) = mpsc::channel();
        let (init_tx, init_rx) = mpsc::sync_channel(1);

        let worker_state = Arc::clone(&state);
        let worker_tx = tx.clone();
        let worker_command = Arc::clone(&on_command);
        let thread = thread::Builder::new()
            .name("ytm-mpris".into())
            .spawn(move || {
                let app = RootInterface { on_command: worker_command.clone() };
                let player = PlayerInterface {
                    state: Arc::clone(&worker_state),
                    on_command: worker_command,
                    notify: worker_tx.clone(),
                };
                let connection = zbus::blocking::connection::Builder::session()
                    .and_then(|builder| builder.serve_at(MPRIS_PATH, app))
                    .and_then(|builder| builder.serve_at(MPRIS_PATH, player))
                    .and_then(|builder| builder.name(DBUS_NAME))
                    .and_then(|builder| builder.build());
                match connection {
                    Ok(connection) => {
                        let _ = init_tx.send(Ok(()));
                        worker_loop(connection, worker_state, rx);
                    }
                    Err(err) => {
                        let _ = init_tx.send(Err(err.to_string()));
                    }
                }
            })
            .map_err(|err| Error::MediaControls(format!("MPRIS: could not start thread: {err}")))?;

        match init_rx.recv() {
            Ok(Ok(())) => Ok(Self { tx, thread: Some(thread) }),
            Ok(Err(err)) => {
                let _ = thread.join();
                Err(Error::MediaControls(format!("MPRIS: {err}")))
            }
            Err(_) => {
                let _ = thread.join();
                Err(Error::MediaControls("MPRIS: service thread stopped".into()))
            }
        }
    }

    pub(super) fn set_now_playing(&mut self, now: &NowPlaying<'_>) -> Result<()> {
        self.request(Update::NowPlaying(TrackMetadata::from(now)))
    }

    pub(super) fn set_playback(&mut self, state: PlaybackState) -> Result<()> {
        self.request(Update::Playback(state))
    }

    pub(super) fn set_volume(&mut self, volume: f64) -> Result<()> {
        self.request(Update::Volume(volume))
    }

    pub(super) fn set_shuffle(&mut self, shuffle: bool) -> Result<()> {
        self.request(Update::Shuffle(shuffle))
    }

    pub(super) fn set_repeat(&mut self, repeat: RepeatMode) -> Result<()> {
        self.request(Update::Repeat(repeat))
    }

    fn request(&self, update: Update) -> Result<()> {
        let (reply_tx, reply_rx) = mpsc::channel();
        self.tx
            .send(WorkerMsg::Update { update, reply: reply_tx })
            .map_err(|_| Error::MediaControls("MPRIS: service thread stopped".into()))?;
        reply_rx.recv().map_err(|_| Error::MediaControls("MPRIS: service thread stopped".into()))?
    }
}

impl Drop for Controls {
    fn drop(&mut self) {
        let _ = self.tx.send(WorkerMsg::Shutdown);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

enum WorkerMsg {
    Update { update: Update, reply: Sender<Result<()>> },
    Seeked(i64),
    Shutdown,
}

enum Update {
    NowPlaying(TrackMetadata),
    Playback(PlaybackState),
    Volume(f64),
    Shuffle(bool),
    Repeat(RepeatMode),
}

fn worker_loop(connection: Connection, state: Arc<Mutex<State>>, rx: Receiver<WorkerMsg>) {
    while let Ok(message) = rx.recv() {
        match message {
            WorkerMsg::Update { update, reply } => {
                let result = apply_update(&connection, &state, update);
                let _ = reply.send(result);
            }
            WorkerMsg::Seeked(position) => {
                let _ = emit_seeked(&connection, position);
            }
            WorkerMsg::Shutdown => break,
        }
    }
}

fn apply_update(connection: &Connection, state: &Mutex<State>, update: Update) -> Result<()> {
    let mut changed = Vec::new();
    let mut seeked = None;
    {
        let mut state = state.lock().unwrap();
        match update {
            Update::NowPlaying(metadata) => {
                let track_changed = metadata.id != state.metadata.id;
                if state.metadata != metadata {
                    state.metadata = metadata;
                    changed.push("Metadata");
                }
                if track_changed {
                    state.position = 0.0;
                    state.anchor = Instant::now();
                }
            }
            Update::Playback(playback) => {
                let now = Instant::now();
                let old_status = state.status;
                let old_position = state.position_at(now);
                match playback {
                    PlaybackState::Stopped => {
                        state.status = Status::Stopped;
                        state.position = 0.0;
                        state.anchor = now;
                    }
                    PlaybackState::Playing(at) => {
                        state.status = Status::Playing;
                        state.position = clean_seconds(at);
                        state.anchor = now;
                    }
                    PlaybackState::Paused(at) => {
                        state.status = Status::Paused;
                        state.position = clean_seconds(at);
                        state.anchor = now;
                    }
                }
                if state.status != old_status {
                    changed.push("PlaybackStatus");
                } else if (state.position_at(now) - old_position).abs() >= POSITION_JUMP_SECONDS {
                    seeked = Some(state.position_us_at(now));
                }
            }
            Update::Volume(volume) => {
                let volume = clean_volume(volume);
                if state.volume != volume {
                    state.volume = volume;
                    changed.push("Volume");
                }
            }
            Update::Shuffle(shuffle) => {
                if state.shuffle != shuffle {
                    state.shuffle = shuffle;
                    changed.push("Shuffle");
                }
            }
            Update::Repeat(repeat) => {
                if state.repeat != repeat {
                    state.repeat = repeat;
                    changed.push("LoopStatus");
                }
            }
        }
    }
    if !changed.is_empty() {
        emit_properties_changed(connection, state, &changed)?;
    }
    if let Some(position) = seeked {
        emit_seeked(connection, position)?;
    }
    Ok(())
}

fn emit_properties_changed(connection: &Connection, state: &Mutex<State>, properties: &[&str]) -> Result<()> {
    let changed = {
        let state = state.lock().unwrap();
        changed_properties(&state, properties)
    };
    connection
        .emit_signal(
            None::<&str>,
            MPRIS_PATH,
            "org.freedesktop.DBus.Properties",
            "PropertiesChanged",
            &(PLAYER_IFACE, changed, Vec::<&str>::new()),
        )
        .map_err(zbus_error)
}

fn emit_seeked(connection: &Connection, position_us: i64) -> Result<()> {
    connection.emit_signal(None::<&str>, MPRIS_PATH, PLAYER_IFACE, "Seeked", &position_us).map_err(zbus_error)
}

fn changed_properties(state: &State, properties: &[&str]) -> HashMap<String, OwnedValue> {
    let mut changed = HashMap::new();
    for &property in properties {
        let value = match property {
            "PlaybackStatus" => owned(Value::new(state.playback_status())),
            "LoopStatus" => owned(Value::new(state.loop_status().to_owned())),
            "Shuffle" => owned(Value::new(state.shuffle)),
            "Metadata" => owned(Value::new(state.metadata_map())),
            "Volume" => owned(Value::new(state.volume)),
            _ => continue,
        };
        changed.insert(property.to_owned(), value);
    }
    changed
}

fn owned(value: Value<'_>) -> OwnedValue {
    OwnedValue::try_from(value).expect("zvariant value converts to owned value")
}

fn zbus_error(err: zbus::Error) -> Error {
    Error::MediaControls(format!("MPRIS: {err}"))
}

struct RootInterface {
    on_command: CommandHandler,
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl RootInterface {
    fn raise(&self) {
        (self.on_command)(MediaCommand::Raise);
    }

    fn quit(&self) {
        (self.on_command)(MediaCommand::Quit);
    }

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &'static str {
        "YouTube Music"
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &'static str {
        "io.github.heditwo.ytm"
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<&'static str> {
        vec!["https", "http"]
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<&'static str> {
        Vec::new()
    }
}

struct PlayerInterface {
    state: Arc<Mutex<State>>,
    on_command: CommandHandler,
    notify: Sender<WorkerMsg>,
}

impl PlayerInterface {
    fn send(&self, command: MediaCommand) {
        (self.on_command)(command);
    }
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl PlayerInterface {
    fn next(&self) {
        self.send(MediaCommand::Next);
    }

    fn previous(&self) {
        self.send(MediaCommand::Previous);
    }

    fn pause(&self) {
        self.send(MediaCommand::Pause);
    }

    fn play_pause(&self) {
        self.send(MediaCommand::TogglePause);
    }

    fn stop(&self) {
        self.send(MediaCommand::Stop);
    }

    fn play(&self) {
        self.send(MediaCommand::Play);
    }

    fn seek(&self, offset: i64) {
        if offset == 0 {
            return;
        }
        let position_us = {
            let mut state = self.state.lock().unwrap();
            if state.status == Status::Stopped {
                return;
            }
            let now = Instant::now();
            let current = state.position_at(now);
            let mut target = (current + offset as f64 / 1_000_000.0).max(0.0);
            if let Some(duration) = state.metadata.duration_us {
                target = target.min(duration as f64 / 1_000_000.0);
            }
            state.position = target;
            state.anchor = now;
            seconds_to_us(target)
        };
        let _ = self.notify.send(WorkerMsg::Seeked(position_us));
        self.send(MediaCommand::SeekBy(offset as f64 / 1_000_000.0));
    }

    fn set_position(&self, track_id: OwnedObjectPath, position: i64) {
        if position < 0 {
            return;
        }
        {
            let mut state = self.state.lock().unwrap();
            if state.status == Status::Stopped || track_id.as_str() != track_path(&state.metadata.id) {
                return;
            }
            if let Some(duration) = state.metadata.duration_us
                && position > duration
            {
                return;
            }
            state.position = position as f64 / 1_000_000.0;
            state.anchor = Instant::now();
        }
        let _ = self.notify.send(WorkerMsg::Seeked(position));
        self.send(MediaCommand::SeekTo(position as f64 / 1_000_000.0));
    }

    fn open_uri(&self, uri: String) {
        if let Some(id) = track_id_from_uri(&uri) {
            self.send(MediaCommand::OpenTrack(id));
        }
    }

    #[zbus(property)]
    fn playback_status(&self) -> &'static str {
        self.state.lock().unwrap().playback_status()
    }

    #[zbus(property)]
    fn loop_status(&self) -> String {
        self.state.lock().unwrap().loop_status().to_owned()
    }

    #[zbus(property)]
    fn set_loop_status(&self, value: &str) -> zbus::fdo::Result<()> {
        let Some(repeat) = repeat_from_mpris(value) else {
            return Err(zbus::fdo::Error::InvalidArgs(format!("invalid LoopStatus: {value}")));
        };
        self.state.lock().unwrap().repeat = repeat;
        self.send(MediaCommand::SetRepeat(repeat));
        Ok(())
    }

    #[zbus(property)]
    fn shuffle(&self) -> bool {
        self.state.lock().unwrap().shuffle
    }

    #[zbus(property)]
    fn set_shuffle(&self, value: bool) {
        self.state.lock().unwrap().shuffle = value;
        self.send(MediaCommand::SetShuffle(value));
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        1.0
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        self.state.lock().unwrap().metadata_map()
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.state.lock().unwrap().volume
    }

    #[zbus(property)]
    fn set_volume(&self, volume: f64) {
        if !volume.is_finite() {
            return;
        }
        let volume = volume.clamp(0.0, 1.0);
        self.state.lock().unwrap().volume = volume;
        self.send(MediaCommand::SetVolume(volume));
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        self.state.lock().unwrap().position_us_at(Instant::now())
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Status {
    #[default]
    Stopped,
    Playing,
    Paused,
}

impl Status {
    fn as_str(self) -> &'static str {
        match self {
            Self::Stopped => "Stopped",
            Self::Playing => "Playing",
            Self::Paused => "Paused",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct TrackMetadata {
    id: String,
    title: String,
    artists: Vec<String>,
    album: Option<String>,
    cover_url: Option<String>,
    url: Option<String>,
    duration_us: Option<i64>,
}

impl From<&NowPlaying<'_>> for TrackMetadata {
    fn from(now: &NowPlaying<'_>) -> Self {
        Self {
            id: now.id.to_owned(),
            title: now.title.to_owned(),
            artists: now
                .artists
                .split(", ")
                .map(str::trim)
                .filter(|artist| !artist.is_empty())
                .map(str::to_owned)
                .collect(),
            album: now.album.filter(|album| !album.is_empty()).map(str::to_owned),
            cover_url: now.cover_url.map(art_url_for_mpris),
            url: (!now.id.is_empty()).then(|| format!("https://music.youtube.com/watch?v={}", now.id)),
            duration_us: now.duration.filter(|duration| duration.is_finite() && *duration >= 0.0).map(seconds_to_us),
        }
    }
}

struct State {
    metadata: TrackMetadata,
    status: Status,
    position: f64,
    anchor: Instant,
    volume: f64,
    shuffle: bool,
    repeat: RepeatMode,
}

impl Default for State {
    fn default() -> Self {
        Self {
            metadata: TrackMetadata::default(),
            status: Status::Stopped,
            position: 0.0,
            anchor: Instant::now(),
            volume: 1.0,
            shuffle: false,
            repeat: RepeatMode::Off,
        }
    }
}

impl State {
    fn playback_status(&self) -> &'static str {
        self.status.as_str()
    }

    fn loop_status(&self) -> &'static str {
        repeat_to_mpris(self.repeat)
    }

    fn position_at(&self, now: Instant) -> f64 {
        match self.status {
            Status::Stopped => 0.0,
            Status::Paused => self.position.max(0.0),
            Status::Playing => {
                let elapsed = now.saturating_duration_since(self.anchor).as_secs_f64();
                (self.position + elapsed).max(0.0)
            }
        }
    }

    fn position_us_at(&self, now: Instant) -> i64 {
        seconds_to_us(self.position_at(now))
    }

    fn metadata_map(&self) -> HashMap<String, OwnedValue> {
        let metadata = &self.metadata;
        let mut map = HashMap::new();
        let path = track_path(&metadata.id);
        let object_path = ObjectPath::try_from(path.as_str()).expect("track path is a valid object path");
        map.insert("mpris:trackid".to_owned(), owned(Value::new(object_path)));
        if let Some(length) = metadata.duration_us {
            map.insert("mpris:length".to_owned(), owned(Value::new(length)));
        }
        if let Some(art_url) = &metadata.cover_url {
            map.insert("mpris:artUrl".to_owned(), owned(Value::new(art_url.clone())));
        }
        map.insert("xesam:title".to_owned(), owned(Value::new(metadata.title.clone())));
        map.insert("xesam:artist".to_owned(), owned(Value::new(metadata.artists.clone())));
        if let Some(album) = &metadata.album {
            map.insert("xesam:album".to_owned(), owned(Value::new(album.clone())));
        }
        if let Some(url) = &metadata.url {
            map.insert("xesam:url".to_owned(), owned(Value::new(url.clone())));
        }
        map
    }
}

fn clean_seconds(seconds: f64) -> f64 {
    if seconds.is_finite() { seconds.max(0.0) } else { 0.0 }
}

fn clean_volume(volume: f64) -> f64 {
    if volume.is_finite() { volume.clamp(0.0, 1.0) } else { 0.0 }
}

fn seconds_to_us(seconds: f64) -> i64 {
    if seconds.is_finite() { (seconds.max(0.0) * 1_000_000.0).round() as i64 } else { 0 }
}

fn repeat_to_mpris(repeat: RepeatMode) -> &'static str {
    match repeat {
        RepeatMode::Off => "None",
        RepeatMode::All => "Playlist",
        RepeatMode::One => "Track",
    }
}

fn repeat_from_mpris(value: &str) -> Option<RepeatMode> {
    match value {
        "None" => Some(RepeatMode::Off),
        "Playlist" => Some(RepeatMode::All),
        "Track" => Some(RepeatMode::One),
        _ => None,
    }
}

fn track_path(track_id: &str) -> String {
    let mut element = String::from("t");
    for byte in track_id.bytes() {
        if byte.is_ascii_alphanumeric() {
            element.push(char::from(byte));
        } else {
            let _ = write!(element, "_{byte:02x}");
        }
    }
    format!("/io/github/heditwo/ytm/track/{element}")
}

fn track_id_from_uri(uri: &str) -> Option<String> {
    let url = url::Url::parse(uri).ok()?;
    if url.host_str() != Some("music.youtube.com") || url.path() != "/watch" {
        return None;
    }
    let id = url.query_pairs().find(|(key, _)| key == "v").map(|(_, value)| value.into_owned())?;
    (!id.is_empty()).then_some(id)
}

fn art_url_for_mpris(url: &str) -> String {
    match url.rsplit_once('=') {
        Some((base, suffix)) if url.contains("googleusercontent.com") && suffix.starts_with('w') => {
            format!("{base}=w{ART_PX}-h{ART_PX}-l90-rj")
        }
        _ => url.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn now_playing<'a>() -> NowPlaying<'a> {
        NowPlaying {
            id: "dQw4w9WgXcQ",
            title: "Harder, Better, Faster, Stronger",
            artists: "Daft Punk, Romanthony",
            album: Some("Discovery"),
            cover_url: Some("https://lh3.googleusercontent.com/abc=w60-h60-l90-rj"),
            duration: Some(224.5),
        }
    }

    #[test]
    fn track_path_is_valid_and_derived_from_the_id() {
        let path = track_path("dQw4w9WgXcQ");
        assert_eq!(path, "/io/github/heditwo/ytm/track/tdQw4w9WgXcQ");
        assert!(ObjectPath::try_from(path.as_str()).is_ok());
        assert_eq!(track_path("abc-def_ghi"), "/io/github/heditwo/ytm/track/tabc_2ddef_5fghi");
        assert!(ObjectPath::try_from(track_path("123-456").as_str()).is_ok());
        assert_ne!(track_path("a-b"), track_path("a_b"));
        assert_eq!(track_path("a"), track_path("a"));
    }

    #[test]
    fn now_playing_maps_to_mpris_metadata() {
        let metadata = TrackMetadata::from(&now_playing());
        let state = State { metadata: metadata.clone(), ..State::default() };
        let map = state.metadata_map();

        let trackid = OwnedObjectPath::try_from(map["mpris:trackid"].try_clone().unwrap()).unwrap();
        assert_eq!(trackid.as_str(), track_path("dQw4w9WgXcQ"));
        let length = i64::try_from(map["mpris:length"].try_clone().unwrap()).unwrap();
        assert_eq!(length, 224_500_000);
        let art = String::try_from(map["mpris:artUrl"].try_clone().unwrap()).unwrap();
        assert_eq!(art, "https://lh3.googleusercontent.com/abc=w512-h512-l90-rj");
        let title = String::try_from(map["xesam:title"].try_clone().unwrap()).unwrap();
        assert_eq!(title, "Harder, Better, Faster, Stronger");
        let artists = Vec::<String>::try_from(map["xesam:artist"].try_clone().unwrap()).unwrap();
        assert_eq!(artists, ["Daft Punk", "Romanthony"]);
        let album = String::try_from(map["xesam:album"].try_clone().unwrap()).unwrap();
        assert_eq!(album, "Discovery");
        let url = String::try_from(map["xesam:url"].try_clone().unwrap()).unwrap();
        assert_eq!(url, "https://music.youtube.com/watch?v=dQw4w9WgXcQ");
    }

    #[test]
    fn metadata_omits_unknown_album_cover_and_duration() {
        let metadata = TrackMetadata::from(&NowPlaying {
            id: "a",
            title: "T",
            artists: "",
            album: None,
            cover_url: None,
            duration: None,
        });
        let state = State { metadata, ..State::default() };
        let map = state.metadata_map();
        assert!(!map.contains_key("mpris:length"));
        assert!(!map.contains_key("mpris:artUrl"));
        assert!(!map.contains_key("xesam:album"));
        assert!(Vec::<String>::try_from(map["xesam:artist"].try_clone().unwrap()).unwrap().is_empty());
    }

    #[test]
    fn repeat_modes_map_to_and_from_mpris_loop_status() {
        assert_eq!(repeat_to_mpris(RepeatMode::Off), "None");
        assert_eq!(repeat_to_mpris(RepeatMode::All), "Playlist");
        assert_eq!(repeat_to_mpris(RepeatMode::One), "Track");
        assert_eq!(repeat_from_mpris("None"), Some(RepeatMode::Off));
        assert_eq!(repeat_from_mpris("Playlist"), Some(RepeatMode::All));
        assert_eq!(repeat_from_mpris("Track"), Some(RepeatMode::One));
        assert_eq!(repeat_from_mpris("Bogus"), None);
        let state = State { repeat: RepeatMode::One, ..State::default() };
        assert_eq!(state.loop_status(), "Track");
    }

    #[test]
    fn position_is_live_while_playing_and_fixed_while_paused() {
        let anchor = Instant::now();
        let playing = State { status: Status::Playing, position: 10.0, anchor, ..State::default() };
        assert!((playing.position_at(anchor + Duration::from_millis(1500)) - 11.5).abs() < 1e-9);
        assert_eq!(playing.position_us_at(anchor + Duration::from_millis(1500)), 11_500_000);

        let paused = State { status: Status::Paused, ..playing };
        assert_eq!(paused.position_at(anchor + Duration::from_secs(30)), 10.0);
        assert_eq!(paused.position_us_at(anchor + Duration::from_secs(30)), 10_000_000);

        let stopped = State { status: Status::Stopped, ..paused };
        assert_eq!(stopped.position_at(anchor + Duration::from_secs(30)), 0.0);
    }

    #[test]
    fn clean_values_handle_bad_input() {
        assert_eq!(clean_seconds(-1.0), 0.0);
        assert_eq!(clean_seconds(f64::NAN), 0.0);
        assert_eq!(clean_volume(2.0), 1.0);
        assert_eq!(clean_volume(f64::INFINITY), 0.0);
        assert_eq!(seconds_to_us(-2.0), 0);
        assert_eq!(seconds_to_us(1.25), 1_250_000);
    }

    #[test]
    fn open_uri_accepts_music_watch_links() {
        assert_eq!(track_id_from_uri("https://music.youtube.com/watch?v=dQw4w9WgXcQ"), Some("dQw4w9WgXcQ".to_owned()));
        assert_eq!(track_id_from_uri("https://music.youtube.com/watch?v=abc&list=RDAMVM"), Some("abc".to_owned()));
        assert_eq!(track_id_from_uri("https://music.youtube.com/playlist?list=abc"), None);
        assert_eq!(track_id_from_uri("https://example.com/watch?v=abc"), None);
        assert_eq!(track_id_from_uri("https://music.youtube.com/watch?v="), None);
        assert_eq!(track_id_from_uri("not a uri"), None);
    }
}
