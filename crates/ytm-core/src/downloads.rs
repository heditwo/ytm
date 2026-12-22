//! Offline downloads: pinned tracks and collections kept in `<data>/downloads/`.
//!
//! Downloads are resumable (`.part` files with HTTP Range requests), run through a bounded pool
//! of two workers, and are queued on disk so they continue after a restart. Each finished track
//! keeps a metadata sidecar with its loudness gain, cover URL and collection links, and cover art
//! is cached for offline display. `Streams::resolve` checks this store before the evictable play
//! cache or the network, so pinned tracks play from disk and are never evicted.

use std::collections::{HashMap, HashSet};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::artwork::cache_key;
use crate::discover::{Collection, CollectionKind};
use crate::paths;
use crate::stream::{self, Stream, Streams, TrackSource};
use crate::{Error, Result, Track};

const MAX_WORKERS: usize = 2;
const CHUNK_SIZE: u64 = 4 * 1024 * 1024;
const PROGRESS_INTERVAL: Duration = Duration::from_millis(100);
const AUDIO_EXTENSIONS: [&str; 2] = ["webm", "m4a"];

/// What `Streams::resolve` reads to serve a pinned download before anything else.
#[derive(Debug, Clone)]
pub(crate) struct Pins {
    dir: PathBuf,
}

impl Pins {
    pub(crate) fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    pub(crate) fn cached(&self, track_id: &str) -> Option<Stream> {
        let tracks = self.dir.join("tracks");
        let name = safe_name(track_id);
        let path =
            AUDIO_EXTENSIONS.iter().map(|ext| tracks.join(format!("{name}.{ext}"))).find(|path| path.is_file())?;
        let gain_db = read_gain(&tracks.join(format!("{name}.json"))).unwrap_or(0.0);
        Some(Stream::local(path.to_string_lossy().into_owned(), gain_db))
    }
}

/// A track kept in the downloads store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedTrack {
    pub track: Track,
    pub size: u64,
    pub collection_ids: Vec<String>,
    pub individual: bool,
}

/// A downloaded collection and how many of its tracks are on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadedCollection {
    pub collection: Collection,
    pub track_ids: Vec<String>,
    pub downloaded: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActiveDownloadState {
    Queued,
    Downloading,
    Failed(String),
}

/// A track queued, downloading or failed in the current session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActiveDownload {
    pub track: Track,
    pub collection_ids: Vec<String>,
    pub bytes: u64,
    pub total: Option<u64>,
    pub state: ActiveDownloadState,
}

/// Everything the Downloads page draws, read from disk-backed state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DownloadsSnapshot {
    pub tracks: Vec<DownloadedTrack>,
    pub collections: Vec<DownloadedCollection>,
    pub active: Vec<ActiveDownload>,
    pub total_bytes: u64,
}

impl DownloadsSnapshot {
    pub fn track(&self, id: &str) -> Option<&DownloadedTrack> {
        self.tracks.iter().find(|entry| entry.track.id == id)
    }

    /// The downloaded tracks of a collection, in collection order.
    pub fn collection_tracks(&self, collection_id: &str) -> Vec<Track> {
        let Some(collection) = self.collections.iter().find(|entry| entry.collection.id == collection_id) else {
            return Vec::new();
        };
        collection
            .track_ids
            .iter()
            .filter_map(|id| self.tracks.iter().find(|entry| &entry.track.id == id))
            .map(|entry| entry.track.clone())
            .collect()
    }
}

/// The state of one track as shown in menus and lists.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrackDownloadStatus {
    NotDownloaded,
    Queued,
    Downloading,
    Downloaded,
    Failed(String),
}

impl TrackDownloadStatus {
    pub fn is_downloaded(&self) -> bool {
        matches!(self, Self::Downloaded)
    }
}

/// Progress notifications, for the UI to refresh its snapshot without polling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DownloadEvent {
    Changed,
    Progress { track_id: String, bytes: u64, total: Option<u64> },
    Completed { track_id: String },
    Failed { track_id: String, error: String },
}

#[derive(Clone)]
pub struct Downloads {
    inner: Arc<Inner>,
}

struct Inner {
    rt: Handle,
    http: reqwest::Client,
    streams: Arc<Streams>,
    dir: PathBuf,
    store: Mutex<Store>,
    subscribers: Mutex<Vec<Sender<DownloadEvent>>>,
}

impl Downloads {
    pub(crate) fn new(rt: Handle, http: reqwest::Client, streams: Arc<Streams>, dir: PathBuf) -> Self {
        let store = Store::open(dir.clone());
        let inner = Arc::new(Inner { rt, http, streams, dir, store: Mutex::new(store), subscribers: Mutex::default() });
        pump(&inner);
        Self { inner }
    }

    /// Pins a single track for offline play.
    pub fn download_track(&self, track: &Track) -> Result<()> {
        let request = {
            let mut store = self.inner.store.lock().unwrap();
            store.enqueue_track(track)?
        };
        if request {
            self.emit(DownloadEvent::Changed);
            pump(&self.inner);
        }
        Ok(())
    }

    /// Pins every track of a collection for offline play.
    pub fn download_collection(&self, collection: &Collection, tracks: &[Track]) -> Result<()> {
        let request = {
            let mut store = self.inner.store.lock().unwrap();
            store.enqueue_collection(collection, tracks)?
        };
        if request {
            self.emit(DownloadEvent::Changed);
        }
        if let Some(cover) = collection.cover.clone() {
            spawn_cover_download(&self.inner, cover);
        }
        pump(&self.inner);
        Ok(())
    }

    /// Removes one track's download, including from any collections it was pinned with.
    pub fn remove_track(&self, track_id: &str) -> Result<()> {
        {
            let mut store = self.inner.store.lock().unwrap();
            let cover = store.remove_track(track_id)?;
            if let Some(cover) = cover {
                store.remove_cover_if_unused(&cover);
            }
        }
        self.emit(DownloadEvent::Changed);
        pump(&self.inner);
        Ok(())
    }

    /// Removes a collection's collection record and every track that only belonged to it.
    pub fn remove_collection(&self, collection_id: &str) -> Result<()> {
        {
            let mut store = self.inner.store.lock().unwrap();
            store.remove_collection(collection_id)?;
        }
        self.emit(DownloadEvent::Changed);
        pump(&self.inner);
        Ok(())
    }

    /// The current downloads, queue and total size.
    pub fn snapshot(&self) -> DownloadsSnapshot {
        self.inner.store.lock().unwrap().snapshot()
    }

    pub fn track_status(&self, track_id: &str) -> TrackDownloadStatus {
        self.inner.store.lock().unwrap().track_status(track_id)
    }

    /// The audio file of a downloaded track, when it exists on disk.
    pub fn local_file(&self, track_id: &str) -> Option<PathBuf> {
        let store = self.inner.store.lock().unwrap();
        store.tracks.get(track_id)?;
        let name = safe_name(track_id);
        AUDIO_EXTENSIONS
            .iter()
            .map(|ext| store.dir.join("tracks").join(format!("{name}.{ext}")))
            .find(|path| path.is_file())
    }

    /// Subscribes to queue, progress and completion events.
    pub fn subscribe(&self) -> Receiver<DownloadEvent> {
        let (tx, rx) = mpsc::channel();
        self.inner.subscribers.lock().unwrap().push(tx);
        rx
    }

    fn emit(&self, event: DownloadEvent) {
        emit(&self.inner, event);
    }
}

fn emit(inner: &Inner, event: DownloadEvent) {
    let mut subscribers = inner.subscribers.lock().unwrap();
    subscribers.retain(|sender| sender.send(event.clone()).is_ok());
}

fn pump(inner: &Arc<Inner>) {
    loop {
        let next = {
            let mut store = inner.store.lock().unwrap();
            if store.running.len() >= MAX_WORKERS {
                break;
            }
            store.start_next()
        };
        let Some(job) = next else { break };
        emit(inner, DownloadEvent::Changed);
        let task_inner = Arc::clone(inner);
        inner.rt.spawn(async move {
            worker(task_inner, job).await;
        });
    }
}

async fn worker(inner: Arc<Inner>, job: Job) {
    let track_id = job.track.id.clone();
    let result = run_download(&inner, &job).await;
    match result {
        Ok(done) => {
            let finished = {
                let mut store = inner.store.lock().unwrap();
                store.finish_job(&track_id, done.gain_db, &done.ext, done.size)
            };
            match finished {
                Ok(true) => emit(&inner, DownloadEvent::Completed { track_id }),
                Ok(false) => {}
                Err(err) => {
                    let message = err.to_string();
                    inner.store.lock().unwrap().fail_job(&track_id, &message);
                    emit(&inner, DownloadEvent::Failed { track_id, error: message });
                }
            }
        }
        Err(err) => {
            let message = err.to_string();
            inner.store.lock().unwrap().fail_job(&track_id, &message);
            emit(&inner, DownloadEvent::Failed { track_id, error: message });
        }
    }
    pump(&inner);
}

struct CompletedAudio {
    ext: String,
    gain_db: f64,
    size: u64,
}

async fn run_download(inner: &Arc<Inner>, job: &Job) -> Result<CompletedAudio> {
    let streams = Arc::clone(&inner.streams);
    let track_id = job.track.id.clone();
    let stream = tokio::task::spawn_blocking(move || streams.resolve(&track_id))
        .await
        .map_err(|err| Error::Action(format!("download resolve task: {err}")))??;
    if let Some(cover) = job.track.cover.as_deref()
        && let Err(err) = download_cover(&inner.http, &inner.dir.join("covers"), cover).await
    {
        eprintln!("ytm: could not download cover for {}: {err}", job.track.id);
    }
    if stream.url.starts_with("http://") || stream.url.starts_with("https://") {
        download_from_url(inner, job, &stream).await
    } else {
        copy_local_audio(inner, job, &stream).await
    }
}

async fn copy_local_audio(inner: &Arc<Inner>, job: &Job, stream: &Stream) -> Result<CompletedAudio> {
    let source_path = PathBuf::from(&stream.url);
    if !source_path.is_file() {
        return Err(Error::NoStream(format!("cached audio for {} is missing", job.track.id)));
    }
    let size = fs::metadata(&source_path)?.len();
    if size == 0 {
        return Err(Error::NoStream(format!("cached audio for {} is empty", job.track.id)));
    }
    let ext = source_path
        .extension()
        .and_then(|ext| ext.to_str())
        .filter(|ext| AUDIO_EXTENSIONS.contains(ext))
        .unwrap_or("webm")
        .to_owned();
    let tracks_dir = inner.dir.join("tracks");
    fs::create_dir_all(&tracks_dir)?;
    let name = safe_name(&job.track.id);
    let part_path = tracks_dir.join(format!("{name}.{ext}.part"));
    fs::copy(&source_path, &part_path)?;
    update_progress(inner, &job.track.id, size, Some(size), true);
    Ok(CompletedAudio { ext, gain_db: stream.gain_db, size })
}

async fn download_from_url(inner: &Arc<Inner>, job: &Job, stream: &Stream) -> Result<CompletedAudio> {
    let source = stream::adhoc_source(&job.track.id, stream);
    let ext = source.ext.to_owned();
    let tracks_dir = inner.dir.join("tracks");
    fs::create_dir_all(&tracks_dir)?;
    let name = safe_name(&job.track.id);
    for other in AUDIO_EXTENSIONS {
        if other != ext {
            fs::remove_file(tracks_dir.join(format!("{name}.{other}.part"))).ok();
        }
    }
    let part_path = tracks_dir.join(format!("{name}.{ext}.part"));
    if let (Some(total), Ok(meta)) = (source.total(), fs::metadata(&part_path))
        && meta.len() > total
    {
        fs::remove_file(&part_path).ok();
    }
    let mut last_emit: Option<Instant> = None;
    let size = fetch_ranges_to_part(&inner.http, &source, &part_path, |bytes, total| {
        let emit_now = last_emit.is_none_or(|at| at.elapsed() >= PROGRESS_INTERVAL);
        if emit_now {
            last_emit = Some(Instant::now());
        }
        update_progress(inner, &job.track.id, bytes, total, emit_now);
    })
    .await?;
    Ok(CompletedAudio { ext, gain_db: stream.gain_db, size })
}

fn update_progress(inner: &Inner, track_id: &str, bytes: u64, total: Option<u64>, notify: bool) {
    let changed = {
        let mut store = inner.store.lock().unwrap();
        store.set_progress(track_id, bytes, total)
    };
    if changed && notify {
        emit(inner, DownloadEvent::Progress { track_id: track_id.to_owned(), bytes, total });
    }
}

/// Downloads the source into `part_path`, resuming at its current length with an HTTP Range
/// request. Partial bytes stay on disk when a request fails, so a later attempt continues.
async fn fetch_ranges_to_part(
    http: &reqwest::Client,
    source: &Arc<TrackSource>,
    part_path: &Path,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<u64> {
    if let Some(parent) = part_path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut start = fs::metadata(part_path).map(|meta| meta.len()).unwrap_or(0);
    let mut total = source.total();
    if let Some(known) = total
        && start > known
    {
        fs::remove_file(part_path).ok();
        start = 0;
    }
    if total.is_some_and(|known| start >= known) && start > 0 {
        on_progress(start, total);
        return Ok(start);
    }
    let mut file = OpenOptions::new().create(true).append(true).open(part_path)?;
    on_progress(start, total);
    loop {
        if let Some(known) = total
            && start >= known
        {
            break;
        }
        let end = start.saturating_add(CHUNK_SIZE - 1);
        let mut opened = stream::open_chunk(http, source, start, end).await?;
        if let Some(known) = source.total() {
            total = Some(known);
        }
        if opened.start != start {
            if opened.start == 0 && start > 0 {
                file.set_len(0)?;
                start = 0;
            } else {
                return Err(invalid_data("upstream returned a different byte range"));
            }
        }
        let mut remaining = opened.end.saturating_sub(opened.start) + 1;
        while remaining > 0 {
            let Some(chunk) = opened.response.chunk().await? else { break };
            let take = chunk.len().min(remaining as usize);
            file.write_all(&chunk[..take])?;
            start += take as u64;
            remaining -= take as u64;
            on_progress(start, total);
            if take < chunk.len() {
                break;
            }
        }
        if remaining > 0 {
            if total.is_some() {
                return Err(Error::Io(std::io::Error::new(
                    std::io::ErrorKind::UnexpectedEof,
                    "download ended before the expected length",
                )));
            }
            break;
        }
    }
    file.flush()?;
    drop(file);
    if start == 0 {
        return Err(invalid_data("download produced no audio"));
    }
    on_progress(start, total);
    Ok(start)
}

async fn download_cover(http: &reqwest::Client, covers_dir: &Path, url: &str) -> Result<()> {
    let path = covers_dir.join(cache_key(url));
    if path.is_file() {
        return Ok(());
    }
    let bytes = http.get(url).send().await?.error_for_status()?.bytes().await?;
    fs::create_dir_all(covers_dir)?;
    let temp = path.with_extension("tmp");
    fs::write(&temp, &bytes)?;
    fs::rename(&temp, &path)?;
    Ok(())
}

fn spawn_cover_download(inner: &Arc<Inner>, url: String) {
    let path = inner.dir.join("covers").join(cache_key(&url));
    if path.is_file() {
        return;
    }
    let task_inner = Arc::clone(inner);
    let rt = task_inner.rt.clone();
    rt.spawn(async move {
        if let Err(err) = download_cover(&task_inner.http, &task_inner.dir.join("covers"), &url).await {
            eprintln!("ytm: could not download cover {url}: {err}");
        } else {
            emit(&task_inner, DownloadEvent::Changed);
        }
    });
}

#[derive(Debug, Clone)]
struct TrackRecord {
    track: Track,
    gain_db: f64,
    ext: String,
    size: u64,
    collection_ids: Vec<String>,
    individual: bool,
    added_at: u64,
}

#[derive(Debug, Clone)]
struct CollectionRecord {
    collection: Collection,
    track_ids: Vec<String>,
    added_at: u64,
}

#[derive(Debug, Clone)]
struct Job {
    track: Track,
    collection_ids: Vec<String>,
    individual: bool,
}

#[derive(Debug, Clone, Copy)]
struct Running {
    bytes: u64,
    total: Option<u64>,
}

struct Store {
    dir: PathBuf,
    tracks: HashMap<String, TrackRecord>,
    order: Vec<String>,
    collections: HashMap<String, CollectionRecord>,
    collection_order: Vec<String>,
    queue: Vec<Job>,
    failed: HashMap<String, String>,
    running: HashMap<String, Running>,
    cancelled: HashSet<String>,
}

impl Store {
    fn open(dir: PathBuf) -> Self {
        paths::ensure_private_dir(&dir).ok();
        paths::ensure_private_dir(&dir.join("tracks")).ok();
        paths::ensure_private_dir(&dir.join("covers")).ok();
        let mut store = Self {
            dir,
            tracks: HashMap::new(),
            order: Vec::new(),
            collections: HashMap::new(),
            collection_order: Vec::new(),
            queue: Vec::new(),
            failed: HashMap::new(),
            running: HashMap::new(),
            cancelled: HashSet::new(),
        };
        store.load_collections();
        store.load_queue();
        store.load_tracks();
        store.cleanup_tracks();
        store.queue.retain(|job| !store.tracks.contains_key(&job.track.id));
        store
    }

    fn tracks_dir(&self) -> PathBuf {
        self.dir.join("tracks")
    }

    fn covers_dir(&self) -> PathBuf {
        self.dir.join("covers")
    }

    fn load_collections(&mut self) {
        let Ok(raw) = fs::read_to_string(self.dir.join("collections.json")) else { return };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else { return };
        let Some(entries) = value.get("collections").and_then(Value::as_array) else { return };
        for entry in entries {
            let Some(collection) = entry.get("collection").and_then(collection_from_json) else { continue };
            let Some(track_ids) = entry
                .get("track_ids")
                .and_then(Value::as_array)
                .map(|ids| ids.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            else {
                continue;
            };
            let added_at = entry.get("added_at").and_then(Value::as_u64).unwrap_or(0);
            self.collection_order.push(collection.id.clone());
            self.collections.insert(collection.id.clone(), CollectionRecord { collection, track_ids, added_at });
        }
    }

    fn load_queue(&mut self) {
        let Ok(raw) = fs::read_to_string(self.dir.join("queue.json")) else { return };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else { return };
        let Some(entries) = value.get("queue").and_then(Value::as_array) else { return };
        for entry in entries {
            let Some(track) = entry.get("track").and_then(track_from_json) else { continue };
            let collection_ids = entry
                .get("collection_ids")
                .and_then(Value::as_array)
                .map(|ids| ids.iter().filter_map(Value::as_str).map(str::to_owned).collect())
                .unwrap_or_default();
            let individual = entry.get("individual").and_then(Value::as_bool).unwrap_or(false);
            self.queue.push(Job { track, collection_ids, individual });
        }
    }

    fn load_tracks(&mut self) {
        let Ok(entries) = fs::read_dir(self.tracks_dir()) else { return };
        let mut loaded = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                continue;
            }
            let Ok(raw) = fs::read_to_string(&path) else { continue };
            let Ok(value) = serde_json::from_str::<Value>(&raw) else { continue };
            let Some(record) = record_from_json(&value) else { continue };
            let audio = self.tracks_dir().join(format!("{}.{}", safe_name(&record.track.id), record.ext));
            if !audio.is_file() {
                continue;
            }
            loaded.push(record);
        }
        loaded.sort_by_key(|record| record.added_at);
        for record in loaded {
            self.order.push(record.track.id.clone());
            self.tracks.insert(record.track.id.clone(), record);
        }
    }

    fn cleanup_tracks(&self) {
        let Ok(entries) = fs::read_dir(self.tracks_dir()) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(ext) = path.extension().and_then(|ext| ext.to_str()) else { continue };
            if ext != "webm" && ext != "m4a" {
                continue;
            }
            let sidecar = path.with_extension("json");
            if !sidecar.is_file() {
                fs::remove_file(path).ok();
            }
        }
    }

    fn persist_queue(&self) -> Result<()> {
        let jobs: Vec<Value> = self.queue.iter().map(job_to_json).collect();
        write_json(&self.dir.join("queue.json"), &json!({ "queue": jobs }))
    }

    fn persist_collections(&self) -> Result<()> {
        let entries: Vec<Value> = self
            .collection_order
            .iter()
            .filter_map(|id| self.collections.get(id))
            .map(|record| {
                json!({
                    "collection": collection_to_json(&record.collection),
                    "track_ids": record.track_ids,
                    "added_at": record.added_at,
                })
            })
            .collect();
        write_json(&self.dir.join("collections.json"), &json!({ "collections": entries }))
    }

    fn enqueue_track(&mut self, track: &Track) -> Result<bool> {
        if let Some(record) = self.tracks.get_mut(&track.id) {
            if !record.individual {
                record.individual = true;
                let record = record.clone();
                write_track_record(&self.dir, &record)?;
                return Ok(true);
            }
            return Ok(false);
        }
        if let Some(job) = self.queue.iter_mut().find(|job| job.track.id == track.id) {
            let was_failed = self.failed.remove(&track.id).is_some();
            if !job.individual || was_failed {
                job.individual = true;
                self.persist_queue()?;
                return Ok(true);
            }
            return Ok(false);
        }
        self.queue.push(Job { track: track.clone(), collection_ids: Vec::new(), individual: true });
        self.failed.remove(&track.id);
        self.persist_queue()?;
        Ok(true)
    }

    fn enqueue_collection(&mut self, collection: &Collection, tracks: &[Track]) -> Result<bool> {
        if tracks.is_empty() {
            return Ok(false);
        }
        let now = unix_millis();
        let existing = self.collections.get(&collection.id).cloned();
        let mut track_ids = existing.as_ref().map(|record| record.track_ids.clone()).unwrap_or_default();
        for track in tracks {
            if !track_ids.iter().any(|id| id == &track.id) {
                track_ids.push(track.id.clone());
            }
        }
        if existing.as_ref().is_none_or(|record| record.collection != *collection || record.track_ids != track_ids) {
            if existing.is_none() {
                self.collection_order.push(collection.id.clone());
            }
            let added_at = existing.map_or(now, |record| record.added_at);
            self.collections.insert(
                collection.id.clone(),
                CollectionRecord { collection: collection.clone(), track_ids, added_at },
            );
            self.persist_collections()?;
        }
        let mut changed = false;
        for track in tracks {
            let mut updated = None;
            if let Some(record) = self.tracks.get_mut(&track.id)
                && !record.collection_ids.iter().any(|id| id == &collection.id)
            {
                record.collection_ids.push(collection.id.clone());
                updated = Some(record.clone());
                changed = true;
            }
            if let Some(record) = updated {
                write_track_record(&self.dir, &record)?;
                continue;
            }
            if self.tracks.contains_key(&track.id) {
                continue;
            }
            if let Some(job) = self.queue.iter_mut().find(|job| job.track.id == track.id) {
                let was_failed = self.failed.remove(&track.id).is_some();
                if !job.collection_ids.iter().any(|id| id == &collection.id) {
                    job.collection_ids.push(collection.id.clone());
                    changed = true;
                }
                if was_failed {
                    changed = true;
                }
                continue;
            }
            self.queue.push(Job {
                track: track.clone(),
                collection_ids: vec![collection.id.clone()],
                individual: false,
            });
            changed = true;
        }
        if changed {
            self.persist_queue()?;
        }
        Ok(true)
    }

    fn remove_track(&mut self, track_id: &str) -> Result<Option<String>> {
        self.failed.remove(track_id);
        if self.running.contains_key(track_id) {
            self.cancelled.insert(track_id.to_owned());
        }
        self.queue.retain(|job| job.track.id != track_id);
        let mut cover = None;
        if let Some(record) = self.tracks.remove(track_id) {
            self.order.retain(|id| id != track_id);
            delete_audio(&self.tracks_dir(), track_id);
            cover = record.track.cover.clone();
        }
        let mut empty_collections = Vec::new();
        for (id, collection) in self.collections.iter_mut() {
            if collection.track_ids.iter().any(|item| item == track_id) {
                collection.track_ids.retain(|item| item != track_id);
                if collection.track_ids.is_empty() {
                    empty_collections.push(id.clone());
                }
            }
        }
        for id in empty_collections {
            self.collections.remove(&id);
            self.collection_order.retain(|item| item != &id);
        }
        self.persist_queue()?;
        self.persist_collections()?;
        Ok(cover)
    }

    fn remove_collection(&mut self, collection_id: &str) -> Result<()> {
        let Some(record) = self.collections.remove(collection_id) else {
            return Ok(());
        };
        self.collection_order.retain(|id| id != collection_id);
        let mut covers = Vec::new();
        for track_id in record.track_ids {
            let keep_updated = if let Some(track) = self.tracks.get_mut(&track_id) {
                track.collection_ids.retain(|id| id != collection_id);
                if track.collection_ids.is_empty() && !track.individual {
                    if let Some(removed) = self.tracks.remove(&track_id) {
                        self.order.retain(|id| id != &track_id);
                        delete_audio(&self.tracks_dir(), &track_id);
                        covers.extend(removed.track.cover);
                    }
                    None
                } else {
                    Some(track.clone())
                }
            } else {
                if let Some(index) = self.queue.iter().position(|job| job.track.id == track_id) {
                    self.queue[index].collection_ids.retain(|id| id != collection_id);
                    if self.queue[index].collection_ids.is_empty() && !self.queue[index].individual {
                        self.failed.remove(&track_id);
                        if self.running.contains_key(&track_id) {
                            self.cancelled.insert(track_id.clone());
                        }
                        self.queue.remove(index);
                    }
                }
                None
            };
            if let Some(track) = keep_updated {
                write_track_record(&self.dir, &track)?;
            }
        }
        for cover in covers {
            self.remove_cover_if_unused(&cover);
        }
        self.persist_queue()?;
        self.persist_collections()?;
        Ok(())
    }

    fn remove_cover_if_unused(&self, cover: &str) {
        let in_use = self.tracks.values().any(|record| record.track.cover.as_deref() == Some(cover))
            || self.collections.values().any(|record| record.collection.cover.as_deref() == Some(cover));
        if !in_use {
            fs::remove_file(self.covers_dir().join(cache_key(cover))).ok();
        }
    }

    fn start_next(&mut self) -> Option<Job> {
        let job = self
            .queue
            .iter()
            .find(|job| !self.failed.contains_key(&job.track.id) && !self.running.contains_key(&job.track.id))
            .cloned()?;
        self.running.insert(job.track.id.clone(), Running { bytes: 0, total: None });
        Some(job)
    }

    fn set_progress(&mut self, track_id: &str, bytes: u64, total: Option<u64>) -> bool {
        let Some(running) = self.running.get_mut(track_id) else { return false };
        let changed = running.bytes != bytes || running.total != total;
        running.bytes = bytes;
        running.total = total;
        changed
    }

    /// Finalizes a completed part file. Returns `Ok(false)` when the job was cancelled meanwhile.
    fn finish_job(&mut self, track_id: &str, gain_db: f64, ext: &str, size: u64) -> Result<bool> {
        let Some(index) = self.queue.iter().position(|job| job.track.id == track_id) else {
            self.running.remove(track_id);
            self.cancelled.remove(track_id);
            delete_audio(&self.tracks_dir(), track_id);
            return Ok(false);
        };
        if self.cancelled.remove(track_id) {
            self.queue.remove(index);
            self.failed.remove(track_id);
            self.running.remove(track_id);
            delete_audio(&self.tracks_dir(), track_id);
            self.persist_queue()?;
            return Ok(false);
        }
        let job = self.queue[index].clone();
        let name = safe_name(track_id);
        let part = self.tracks_dir().join(format!("{name}.{ext}.part"));
        let audio = self.tracks_dir().join(format!("{name}.{ext}"));
        if part.is_file() {
            fs::rename(&part, &audio)?;
        } else if !audio.is_file() {
            return Err(invalid_data("download part file is missing"));
        }
        let record = TrackRecord {
            track: job.track,
            gain_db,
            ext: ext.to_owned(),
            size,
            collection_ids: job.collection_ids,
            individual: job.individual,
            added_at: unix_millis(),
        };
        if let Err(err) = write_track_record(&self.dir, &record) {
            fs::remove_file(&audio).ok();
            return Err(err);
        }
        self.queue.remove(index);
        self.failed.remove(track_id);
        self.running.remove(track_id);
        self.order.push(track_id.to_owned());
        self.tracks.insert(track_id.to_owned(), record);
        self.persist_queue()?;
        Ok(true)
    }

    fn fail_job(&mut self, track_id: &str, error: &str) {
        self.running.remove(track_id);
        self.cancelled.remove(track_id);
        if self.queue.iter().any(|job| job.track.id == track_id) {
            self.failed.insert(track_id.to_owned(), error.to_owned());
        }
    }

    fn snapshot(&self) -> DownloadsSnapshot {
        let tracks: Vec<DownloadedTrack> = self
            .order
            .iter()
            .filter_map(|id| self.tracks.get(id))
            .map(|record| DownloadedTrack {
                track: record.track.clone(),
                size: record.size,
                collection_ids: record.collection_ids.clone(),
                individual: record.individual,
            })
            .collect();
        let total_bytes = tracks.iter().map(|track| track.size).sum();
        let collections: Vec<DownloadedCollection> = self
            .collection_order
            .iter()
            .filter_map(|id| self.collections.get(id))
            .map(|record| DownloadedCollection {
                collection: record.collection.clone(),
                downloaded: record.track_ids.iter().filter(|id| self.tracks.contains_key(*id)).count(),
                track_ids: record.track_ids.clone(),
            })
            .collect();
        let active: Vec<ActiveDownload> = self
            .queue
            .iter()
            .map(|job| {
                let (bytes, total, state) = if let Some(error) = self.failed.get(&job.track.id) {
                    (0, None, ActiveDownloadState::Failed(error.clone()))
                } else if let Some(running) = self.running.get(&job.track.id) {
                    (running.bytes, running.total, ActiveDownloadState::Downloading)
                } else {
                    (0, None, ActiveDownloadState::Queued)
                };
                ActiveDownload {
                    track: job.track.clone(),
                    collection_ids: job.collection_ids.clone(),
                    bytes,
                    total,
                    state,
                }
            })
            .collect();
        DownloadsSnapshot { tracks, collections, active, total_bytes }
    }

    fn track_status(&self, track_id: &str) -> TrackDownloadStatus {
        if self.tracks.contains_key(track_id) {
            return TrackDownloadStatus::Downloaded;
        }
        if let Some(error) = self.failed.get(track_id) {
            return TrackDownloadStatus::Failed(error.clone());
        }
        if self.running.contains_key(track_id) {
            return TrackDownloadStatus::Downloading;
        }
        if self.queue.iter().any(|job| job.track.id == track_id) {
            return TrackDownloadStatus::Queued;
        }
        TrackDownloadStatus::NotDownloaded
    }
}

fn write_track_record(dir: &Path, record: &TrackRecord) -> Result<()> {
    let path = dir.join("tracks").join(format!("{}.json", safe_name(&record.track.id)));
    write_json(&path, &record_to_json(record))
}

fn delete_audio(tracks_dir: &Path, track_id: &str) {
    let name = safe_name(track_id);
    for ext in AUDIO_EXTENSIONS {
        fs::remove_file(tracks_dir.join(format!("{name}.{ext}"))).ok();
        fs::remove_file(tracks_dir.join(format!("{name}.{ext}.part"))).ok();
    }
    fs::remove_file(tracks_dir.join(format!("{name}.json"))).ok();
}

fn write_json(path: &Path, value: &Value) -> Result<()> {
    let text = serde_json::to_string(value).map_err(invalid_data)?;
    paths::write_private(path, &text)
}

fn read_gain(path: &Path) -> Option<f64> {
    let raw = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;
    value.get("gain_db")?.as_f64()
}

fn invalid_data(message: impl ToString) -> Error {
    Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, message.to_string()))
}

fn unix_millis() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_millis() as u64)
}

fn safe_name(track_id: &str) -> String {
    let name: String =
        track_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if name.is_empty() { "_".into() } else { name }
}

fn track_to_json(track: &Track) -> Value {
    let artist_links: Vec<Value> =
        track.artist_links.iter().map(|link| json!({ "id": link.id, "name": link.name })).collect();
    json!({
        "id": track.id,
        "title": track.title,
        "artists": track.artists,
        "artist_links": artist_links,
        "album": track.album,
        "album_id": track.album_id,
        "duration": track.duration,
        "cover": track.cover,
    })
}

fn track_from_json(value: &Value) -> Option<Track> {
    let artist_links = value
        .get("artist_links")
        .and_then(Value::as_array)
        .map(|links| {
            links
                .iter()
                .filter_map(|link| {
                    Some(crate::ArtistLink {
                        id: link.get("id").and_then(Value::as_str).map(str::to_owned),
                        name: link.get("name").and_then(Value::as_str)?.to_owned(),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Track {
        id: value.get("id")?.as_str()?.to_owned(),
        title: value.get("title").and_then(Value::as_str).unwrap_or("").to_owned(),
        artists: value.get("artists").and_then(Value::as_str).unwrap_or("").to_owned(),
        artist_links,
        album: value.get("album").and_then(Value::as_str).map(str::to_owned),
        album_id: value.get("album_id").and_then(Value::as_str).map(str::to_owned),
        duration: value.get("duration").and_then(Value::as_u64).map(|value| value as u32),
        cover: value.get("cover").and_then(Value::as_str).map(str::to_owned),
    })
}

fn collection_to_json(collection: &Collection) -> Value {
    let kind = match collection.kind {
        CollectionKind::Playlist => "playlist",
        CollectionKind::Album => "album",
        CollectionKind::Mix => "mix",
        CollectionKind::Artist => "artist",
    };
    json!({
        "id": collection.id,
        "kind": kind,
        "title": collection.title,
        "subtitle": collection.subtitle,
        "cover": collection.cover,
    })
}

fn collection_from_json(value: &Value) -> Option<Collection> {
    let kind = match value.get("kind")?.as_str()? {
        "playlist" => CollectionKind::Playlist,
        "album" => CollectionKind::Album,
        "mix" => CollectionKind::Mix,
        "artist" => CollectionKind::Artist,
        _ => return None,
    };
    Some(Collection {
        id: value.get("id")?.as_str()?.to_owned(),
        kind,
        title: value.get("title").and_then(Value::as_str).unwrap_or("").to_owned(),
        subtitle: value.get("subtitle").and_then(Value::as_str).unwrap_or("").to_owned(),
        cover: value.get("cover").and_then(Value::as_str).map(str::to_owned),
    })
}

fn record_to_json(record: &TrackRecord) -> Value {
    json!({
        "track": track_to_json(&record.track),
        "gain_db": record.gain_db,
        "ext": record.ext,
        "size": record.size,
        "collection_ids": record.collection_ids,
        "individual": record.individual,
        "added_at": record.added_at,
    })
}

fn record_from_json(value: &Value) -> Option<TrackRecord> {
    let track = value.get("track").and_then(track_from_json)?;
    let ext = value.get("ext").and_then(Value::as_str)?;
    if !AUDIO_EXTENSIONS.contains(&ext) {
        return None;
    }
    Some(TrackRecord {
        track,
        gain_db: value.get("gain_db").and_then(Value::as_f64).unwrap_or(0.0),
        ext: ext.to_owned(),
        size: value.get("size").and_then(Value::as_u64).unwrap_or(0),
        collection_ids: value
            .get("collection_ids")
            .and_then(Value::as_array)
            .map(|ids| ids.iter().filter_map(Value::as_str).map(str::to_owned).collect())
            .unwrap_or_default(),
        individual: value.get("individual").and_then(Value::as_bool).unwrap_or(false),
        added_at: value.get("added_at").and_then(Value::as_u64).unwrap_or(0),
    })
}

fn job_to_json(job: &Job) -> Value {
    json!({
        "track": track_to_json(&job.track),
        "collection_ids": job.collection_ids,
        "individual": job.individual,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read};
    use std::net::{TcpListener, TcpStream};
    use std::thread;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ytm-downloads-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn track(id: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("Title {id}"),
            artists: "Artist".into(),
            artist_links: vec![crate::ArtistLink { id: Some("UC1".into()), name: "Artist".into() }],
            album: Some("Album".into()),
            album_id: Some("MPREb_album".into()),
            duration: Some(180),
            cover: Some("https://example.test/cover.jpg".into()),
        }
    }

    fn collection(id: &str) -> Collection {
        Collection {
            id: id.into(),
            kind: CollectionKind::Playlist,
            title: format!("Collection {id}"),
            subtitle: "2 songs".into(),
            cover: Some("https://example.test/collection.jpg".into()),
        }
    }

    #[test]
    fn queue_persists_across_restart_and_resumes_completed_tracks() {
        let dir = temp_dir("queue");
        let mut store = Store::open(dir.clone());
        let tracks = vec![track("a"), track("b")];
        store.enqueue_collection(&collection("pl"), &tracks).unwrap();
        store.enqueue_track(&track("c")).unwrap();
        assert!(dir.join("queue.json").is_file());
        assert!(dir.join("collections.json").is_file());
        assert_eq!(store.snapshot().active.len(), 3);

        let job = store.start_next().unwrap();
        assert_eq!(job.track.id, "a");
        assert_eq!(job.collection_ids, ["pl"]);
        fs::write(dir.join("tracks").join("a.webm.part"), b"audio").unwrap();
        assert!(store.finish_job("a", -1.5, "webm", 5).unwrap());
        assert!(dir.join("tracks").join("a.webm").is_file());

        let reopened = Store::open(dir.clone());
        let snapshot = reopened.snapshot();
        assert_eq!(snapshot.tracks.len(), 1);
        assert_eq!(snapshot.tracks[0].track.id, "a");
        assert_eq!(snapshot.tracks[0].track.cover.as_deref(), Some("https://example.test/cover.jpg"));
        assert_eq!(snapshot.collections.len(), 1);
        assert_eq!(snapshot.collections[0].downloaded, 1);
        assert_eq!(snapshot.collections[0].track_ids, ["a", "b"]);
        let active_ids: Vec<&str> = snapshot.active.iter().map(|a| a.track.id.as_str()).collect();
        assert_eq!(active_ids, ["b", "c"]);
        assert!(snapshot.active.iter().all(|a| a.state == ActiveDownloadState::Queued));
        let sidecar = fs::read_to_string(dir.join("tracks").join("a.json")).unwrap();
        assert!(sidecar.contains("\"gain_db\":-1.5"));
        assert!(sidecar.contains("Title a"));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn collection_removal_keeps_individually_pinned_tracks() {
        let dir = temp_dir("collections");
        let mut store = Store::open(dir.clone());
        let tracks = vec![track("a"), track("b")];
        store.enqueue_collection(&collection("pl"), &tracks).unwrap();
        store.enqueue_track(&track("a")).unwrap();
        let job = store.start_next().unwrap();
        assert_eq!(job.track.id, "a");
        assert!(job.individual);
        assert_eq!(job.collection_ids, ["pl"]);
        fs::write(dir.join("tracks").join("a.webm.part"), b"audio").unwrap();
        store.finish_job("a", 0.0, "webm", 5).unwrap();
        store.remove_collection("pl").unwrap();
        let snapshot = store.snapshot();
        assert_eq!(snapshot.collections.len(), 0);
        assert_eq!(snapshot.tracks.len(), 1);
        assert_eq!(snapshot.tracks[0].track.id, "a");
        assert!(snapshot.active.is_empty());
        assert!(dir.join("tracks").join("a.webm").is_file());
        store.remove_track("a").unwrap();
        assert!(store.snapshot().tracks.is_empty());
        assert!(!dir.join("tracks").join("a.webm").exists());
        assert!(!dir.join("tracks").join("a.json").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failed_job_persists_and_retries_after_restart() {
        let dir = temp_dir("failed");
        let mut store = Store::open(dir.clone());
        store.enqueue_track(&track("a")).unwrap();
        let job = store.start_next().unwrap();
        assert_eq!(job.track.id, "a");
        store.fail_job("a", "offline");
        assert!(matches!(store.track_status("a"), TrackDownloadStatus::Failed(_)));
        assert!(store.start_next().is_none(), "failed job waits for restart or retry");
        let reopened = Store::open(dir.clone());
        assert_eq!(reopened.snapshot().active.len(), 1);
        assert_eq!(reopened.snapshot().active[0].state, ActiveDownloadState::Queued);
        fs::remove_dir_all(&dir).unwrap();
    }

    fn fake_server(data: Arc<Vec<u8>>, ranges: Arc<Mutex<Vec<String>>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let clen = data.len();
        thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let data = Arc::clone(&data);
                let ranges = Arc::clone(&ranges);
                thread::spawn(move || serve(socket, data, ranges));
            }
        });
        format!("http://{addr}/videoplayback?mime=audio%2Fwebm&clen={clen}")
    }

    fn serve(mut socket: TcpStream, data: Arc<Vec<u8>>, ranges: Arc<Mutex<Vec<String>>>) {
        let mut reader = BufReader::new(socket.try_clone().unwrap());
        let mut line = String::new();
        if reader.read_line(&mut line).unwrap_or(0) == 0 {
            return;
        }
        let mut range = None;
        loop {
            let mut header = String::new();
            if reader.read_line(&mut header).unwrap_or(0) == 0 || header == "\r\n" {
                break;
            }
            if let Some((name, value)) = header.split_once(':')
                && name.eq_ignore_ascii_case("range")
            {
                range = Some(value.trim().to_owned());
            }
        }
        if let Some(range) = &range {
            ranges.lock().unwrap().push(range.clone());
        }
        let total = data.len() as u64;
        let (start, end) = match range.as_deref().and_then(|r| r.strip_prefix("bytes=")).and_then(|r| r.split_once('-'))
        {
            Some((start, end)) => {
                let start: u64 = start.parse().unwrap_or(0);
                let end: u64 = end.parse().unwrap_or(total.saturating_sub(1)).min(total.saturating_sub(1));
                (start, end)
            }
            None => (0, total.saturating_sub(1)),
        };
        let empty: Vec<u8> = Vec::new();
        let body: &[u8] = if start <= end { &data[start as usize..=end as usize] } else { &empty };
        let headers = format!(
            "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {start}-{end}/{total}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        let _ = socket.write_all(headers.as_bytes());
        let _ = socket.write_all(body);
        let _ = socket.flush();
    }

    #[test]
    fn resumes_download_from_part_bytes_with_range() {
        let dir = temp_dir("resume");
        let data: Arc<Vec<u8>> = Arc::new((0..5000).map(|i| (i % 251) as u8).collect());
        let ranges = Arc::new(Mutex::new(Vec::new()));
        let url = fake_server(Arc::clone(&data), Arc::clone(&ranges));
        let source = stream::adhoc_source("track", &Stream::local(url, -1.0));
        let part = dir.join("track.webm.part");
        fs::write(&part, &data[..1200]).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let http = reqwest::Client::new();
        let mut progress = Vec::new();
        let size = runtime
            .block_on(fetch_ranges_to_part(&http, &source, &part, |bytes, total| progress.push((bytes, total))))
            .unwrap();
        assert_eq!(size, data.len() as u64);
        assert_eq!(fs::read(&part).unwrap(), *data);
        let requested = ranges.lock().unwrap().clone();
        assert_eq!(requested, ["bytes=1200-4999"]);
        assert_eq!(progress.last(), Some(&(5000, Some(5000))));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failed_resume_keeps_partial_bytes() {
        let dir = temp_dir("resume-failed");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                let mut socket = socket;
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf);
                let _ = socket
                    .write_all(b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });
        let source = stream::adhoc_source(
            "track",
            &Stream::local(format!("http://{addr}/audio?mime=audio%2Fwebm&clen=5000"), 0.0),
        );
        let part = dir.join("track.webm.part");
        fs::write(&part, b"partial").unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let result = runtime.block_on(fetch_ranges_to_part(&reqwest::Client::new(), &source, &part, |_, _| {}));
        assert!(result.is_err());
        assert_eq!(fs::read(&part).unwrap(), b"partial");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn resolves_pinned_download_first_and_never_evicts_it() {
        let dir = temp_dir("pinned");
        let downloads_dir = dir.join("downloads");
        let mut store = Store::open(downloads_dir.clone());
        store.enqueue_track(&track("pinned")).unwrap();
        let job = store.start_next().unwrap();
        assert_eq!(job.track.id, "pinned");
        fs::write(downloads_dir.join("tracks").join("pinned.webm.part"), b"0123456789").unwrap();
        store.finish_job("pinned", -2.5, "webm", 10).unwrap();
        let pinned_file = downloads_dir.join("tracks").join("pinned.webm");
        assert!(pinned_file.is_file());

        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build().unwrap();
        let rustypipe = {
            let _guard = runtime.enter();
            rustypipe::client::RustyPipe::builder().storage_dir(dir.join("rp")).no_botguard().build().unwrap()
        };
        let library = Arc::new(crate::Library::open(Path::new(":memory:")).unwrap());
        let streams = Arc::new(Streams::new(
            runtime.handle().clone(),
            rustypipe,
            reqwest::Client::new(),
            library,
            dir.join("cookies.txt"),
            dir.join("players"),
            dir.join("streams"),
            dir.join("audio"),
            downloads_dir.clone(),
        ));
        let (stream, source) = streams.resolve_with_source("pinned").unwrap();
        assert_eq!(source, crate::StreamSource::DiskAudio);
        assert_eq!(stream.url, pinned_file.to_string_lossy());
        assert_eq!(stream.gain_db, -2.5);

        let audio_dir = dir.join("audio");
        fs::create_dir_all(&audio_dir).unwrap();
        let old = audio_dir.join("old.webm");
        let file = fs::OpenOptions::new().write(true).create(true).truncate(false).open(&old).unwrap();
        file.set_len(2 * 1024 * 1024 * 1024 + 1).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1)).unwrap();
        drop(file);
        let mut writer = streams.disk_cache().begin_write("new", "webm", 0.0, 3).unwrap();
        writer.write(0, b"abc").unwrap();
        assert!(!old.exists(), "the audio cache evicts its own least recently used file");
        assert!(pinned_file.is_file(), "pinned downloads are never evicted");
        assert!(downloads_dir.join("tracks").join("pinned.json").is_file());
        streams.resolve_with_source("pinned").unwrap();
        drop(runtime);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn downloads_and_reads_covers_offline() {
        let dir = temp_dir("covers");
        let covers = dir.join("covers");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            if let Ok((mut socket, _)) = listener.accept() {
                let mut buf = [0u8; 1024];
                let _ = socket.read(&mut buf);
                let _ = socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nJPEG");
            }
        });
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let http = reqwest::Client::new();
        let url = format!("http://{addr}/cover.jpg");
        runtime.block_on(download_cover(&http, &covers, &url)).unwrap();
        assert!(covers.join(cache_key(&url)).is_file());
        let artwork = crate::artwork::Artwork::new(runtime.handle().clone(), http, dir.join("thumbs"), covers.clone());
        assert_eq!(artwork.fetch(&url).unwrap(), b"JPEG");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn metadata_json_is_written_privately_and_atomically() {
        use serde_json::json;

        let dir = temp_dir("metadata-perms");
        let path = dir.join("collections.json");
        write_json(&path, &json!({ "collections": [] })).unwrap();
        write_json(&path, &json!({ "collections": [1] })).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "{\"collections\":[1]}");
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["collections.json".to_owned()]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
