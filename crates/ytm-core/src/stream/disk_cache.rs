//! Disk caches: stream URLs in `<cache>/streams/urls.json` until expiry, and downloaded audio in
//! `<cache>/audio/<id>.<ext>` with gain in `<id>.json`. Local files replace network URLs and
//! evict LRU above the cap.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};
use tokio::runtime::Handle;
use url::Url;

use super::Stream;
use crate::paths;
use crate::settings::DEFAULT_AUDIO_CACHE_LIMIT;
use crate::{Error, Result};

/// Request chunk size; googlevideo can refuse unbounded requests.
const CHUNK_SIZE: u64 = 10 * 1024 * 1024;
const LOCAL_LIFETIME: Duration = Duration::from_secs(365 * 24 * 60 * 60);
const AUDIO_EXTENSIONS: [&str; 2] = ["webm", "m4a"];
/// Startup removes `.part` files older than this.
const PART_MAX_AGE: Duration = Duration::from_secs(60 * 60);

pub(crate) struct DiskCache {
    urls: UrlCache,
    audio: AudioCache,
}

impl DiskCache {
    pub(crate) fn new(rt: Handle, http: reqwest::Client, url_dir: PathBuf, audio_dir: PathBuf) -> Self {
        Self { urls: UrlCache::new(url_dir), audio: AudioCache::new(rt, http, audio_dir) }
    }

    pub(crate) fn load_url(&self, track_id: &str) -> Option<Stream> {
        self.urls.load(track_id)
    }

    pub(crate) fn save_url(&self, track_id: &str, stream: &Stream) -> Result<()> {
        self.urls.save(track_id, stream)
    }

    pub(crate) fn clear_urls(&self) -> Result<()> {
        self.urls.clear()
    }

    pub(crate) fn remove_url(&self, track_id: &str) -> Result<()> {
        self.urls.remove(track_id)
    }

    pub(crate) fn cached_audio(&self, track_id: &str) -> Option<Stream> {
        self.audio.cached(track_id)
    }

    pub(crate) fn audio_file(&self, track_id: &str) -> Option<PathBuf> {
        self.audio.path(track_id)
    }

    pub(crate) fn is_cached(&self, track_id: &str) -> bool {
        self.audio.path(track_id).is_some()
    }

    pub(crate) fn is_download_active(&self, track_id: &str) -> bool {
        self.audio.is_download_active(track_id)
    }

    pub(crate) fn begin_write(&self, track_id: &str, ext: &str, gain_db: f64, total: u64) -> Option<AudioWriter> {
        self.audio.begin_write(track_id, ext, gain_db, total)
    }

    pub(crate) fn start_download(&self, track_id: &str, stream: &Stream) {
        self.audio.start_download(track_id, stream);
    }

    pub(crate) fn set_audio_limit(&self, bytes: u64) {
        self.audio.set_limit(bytes);
    }

    pub(crate) fn audio_usage(&self) -> u64 {
        self.audio.usage()
    }

    pub(crate) fn clear_audio(&self) -> Result<()> {
        self.audio.clear()
    }
}

struct UrlEntry {
    url: String,
    user_agent: Option<String>,
    gain_db: f64,
    expires_at: u64,
}

impl UrlEntry {
    fn to_json(&self) -> Value {
        json!({
            "url": self.url,
            "user_agent": self.user_agent,
            "gain_db": self.gain_db,
            "expires_at": self.expires_at,
        })
    }

    fn from_json(value: &Value) -> Option<Self> {
        Some(Self {
            url: value.get("url")?.as_str()?.to_owned(),
            user_agent: value.get("user_agent").and_then(Value::as_str).map(str::to_owned),
            gain_db: value.get("gain_db").and_then(Value::as_f64).unwrap_or(0.0),
            expires_at: value.get("expires_at")?.as_u64()?,
        })
    }
}

struct UrlCache {
    dir: PathBuf,
    lock: Mutex<()>,
}

impl UrlCache {
    fn new(dir: PathBuf) -> Self {
        Self { dir, lock: Mutex::default() }
    }

    fn path(&self) -> PathBuf {
        self.dir.join("urls.json")
    }

    fn load(&self, track_id: &str) -> Option<Stream> {
        let _guard = self.lock.lock().unwrap();
        let raw = fs::read_to_string(self.path()).ok()?;
        let Ok(Value::Object(mut entries)) = serde_json::from_str::<Value>(&raw) else {
            return None;
        };
        let now = unix_now();
        let before = entries.len();
        let mut matched = None;
        entries.retain(|id, value| {
            let Some(entry) = UrlEntry::from_json(value) else {
                return false;
            };
            if entry.expires_at <= now {
                return false;
            }
            if id.as_str() == track_id {
                matched = Some(entry);
            }
            true
        });
        if entries.len() != before {
            let _ = self.write_entries(&entries);
        }
        let entry = matched?;
        Some(Stream {
            url: entry.url,
            user_agent: entry.user_agent,
            gain_db: entry.gain_db,
            expires: Instant::now() + Duration::from_secs(entry.expires_at - now),
        })
    }

    fn save(&self, track_id: &str, stream: &Stream) -> Result<()> {
        let remaining = stream.expires.saturating_duration_since(Instant::now()).as_secs();
        if remaining == 0 {
            return Ok(());
        }
        let entry = UrlEntry {
            url: stream.url.clone(),
            user_agent: stream.user_agent.clone(),
            gain_db: stream.gain_db,
            expires_at: unix_now() + remaining,
        };
        let _guard = self.lock.lock().unwrap();
        let mut entries = read_entries(&self.path());
        let now = unix_now();
        entries.retain(|_, value| UrlEntry::from_json(value).is_some_and(|entry| entry.expires_at > now));
        entries.insert(track_id.to_owned(), entry.to_json());
        self.write_entries(&entries)
    }

    fn clear(&self) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        remove_file_if_exists(&self.path())
    }

    fn remove(&self, track_id: &str) -> Result<()> {
        let _guard = self.lock.lock().unwrap();
        let mut entries = read_entries(&self.path());
        if entries.remove(track_id).is_some() {
            self.write_entries(&entries)?;
        }
        Ok(())
    }

    fn write_entries(&self, entries: &Map<String, Value>) -> Result<()> {
        if entries.is_empty() {
            return remove_file_if_exists(&self.path());
        }
        fs::create_dir_all(&self.dir)?;
        let text = serde_json::to_string(&Value::Object(entries.clone()))
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        paths::write_private(&self.path(), &text)
    }
}

fn read_entries(path: &Path) -> Map<String, Value> {
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok())
        .and_then(|value| match value {
            Value::Object(entries) => Some(entries),
            _ => None,
        })
        .unwrap_or_default()
}

fn remove_file_if_exists(path: &Path) -> Result<()> {
    match fs::remove_file(path) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
        _ => Ok(()),
    }
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs())
}

struct AudioCache {
    rt: Handle,
    http: reqwest::Client,
    dir: PathBuf,
    downloads: Arc<Mutex<HashSet<String>>>,
    limit: Arc<AtomicU64>,
    evict: Arc<Mutex<()>>,
}

impl AudioCache {
    fn new(rt: Handle, http: reqwest::Client, dir: PathBuf) -> Self {
        cleanup_stale_parts(&dir, PART_MAX_AGE);
        Self {
            rt,
            http,
            dir,
            downloads: Arc::default(),
            limit: Arc::new(AtomicU64::new(DEFAULT_AUDIO_CACHE_LIMIT)),
            evict: Arc::default(),
        }
    }

    fn set_limit(&self, bytes: u64) {
        self.limit.store(bytes, Ordering::Relaxed);
        let _guard = self.evict.lock().unwrap();
        let active = self.downloads.lock().unwrap();
        evict_lru(&self.dir, bytes, &active);
    }

    fn usage(&self) -> u64 {
        directory_size(&self.dir)
    }

    fn clear(&self) -> Result<()> {
        match fs::remove_dir_all(&self.dir) {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
            _ => Ok(()),
        }
    }

    fn path(&self, track_id: &str) -> Option<PathBuf> {
        let name = safe_name(track_id);
        AUDIO_EXTENSIONS.iter().map(|ext| self.dir.join(format!("{name}.{ext}"))).find(|path| path.is_file())
    }

    fn cached(&self, track_id: &str) -> Option<Stream> {
        let name = safe_name(track_id);
        let path = self.path(track_id)?;
        touch(&path);
        let gain_db = read_gain(&self.dir.join(format!("{name}.json"))).unwrap_or(0.0);
        Some(Stream {
            url: path.to_string_lossy().into_owned(),
            user_agent: None,
            gain_db,
            expires: Instant::now() + LOCAL_LIFETIME,
        })
    }

    fn is_download_active(&self, track_id: &str) -> bool {
        self.downloads.lock().unwrap().contains(track_id)
    }

    fn claim(&self, track_id: &str) -> Option<InFlightGuard> {
        let mut downloads = self.downloads.lock().unwrap();
        if !downloads.insert(track_id.to_owned()) {
            return None;
        }
        Some(InFlightGuard { downloads: Arc::clone(&self.downloads), track_id: track_id.to_owned() })
    }

    fn begin_write(&self, track_id: &str, ext: &str, gain_db: f64, total: u64) -> Option<AudioWriter> {
        if total == 0 || self.path(track_id).is_some() {
            return None;
        }
        let ext = if ext == "m4a" { "m4a" } else { "webm" };
        let in_flight = self.claim(track_id)?;
        let name = safe_name(track_id);
        let part = self.dir.join(format!("{name}.{ext}.part"));
        let final_path = self.dir.join(format!("{name}.{ext}"));
        let sidecar = self.dir.join(format!("{name}.json"));
        if let Err(err) = fs::create_dir_all(&self.dir) {
            eprintln!("ytm: audio cache dir: {err}");
            return None;
        }
        let file = match File::create(&part) {
            Ok(file) => file,
            Err(err) => {
                eprintln!("ytm: audio cache file for {track_id}: {err}");
                return None;
            }
        };
        Some(AudioWriter {
            dir: self.dir.clone(),
            total,
            gain_db,
            part,
            final_path,
            sidecar,
            file: Some(file),
            written: 0,
            finished: false,
            limit: Arc::clone(&self.limit),
            evict: Arc::clone(&self.evict),
            downloads: Arc::clone(&self.downloads),
            _in_flight: in_flight,
        })
    }

    fn start_download(&self, track_id: &str, stream: &Stream) {
        if self.path(track_id).is_some() {
            return;
        }
        let Some(in_flight) = self.claim(track_id) else { return };
        let name = safe_name(track_id);
        let http = self.http.clone();
        let dir = self.dir.clone();
        let url = stream.url.clone();
        let user_agent = stream.user_agent.clone();
        let gain_db = stream.gain_db;
        let ext = audio_ext(&url);
        let track = track_id.to_owned();
        let limit = Arc::clone(&self.limit);
        let evict = Arc::clone(&self.evict);
        let downloads = Arc::clone(&self.downloads);
        self.rt.spawn(async move {
            let _in_flight = in_flight;
            let result = download_audio(
                &http,
                &dir,
                &name,
                &url,
                user_agent.as_deref(),
                ext,
                gain_db,
                &evict,
                &limit,
                &downloads,
            )
            .await;
            if let Err(err) = result {
                eprintln!("ytm: cache audio for {track}: {err}");
            }
        });
    }
}

pub(crate) struct AudioWriter {
    dir: PathBuf,
    total: u64,
    gain_db: f64,
    part: PathBuf,
    final_path: PathBuf,
    sidecar: PathBuf,
    file: Option<File>,
    written: u64,
    finished: bool,
    limit: Arc<AtomicU64>,
    evict: Arc<Mutex<()>>,
    downloads: Arc<Mutex<HashSet<String>>>,
    _in_flight: InFlightGuard,
}

impl AudioWriter {
    pub(crate) fn write(&mut self, offset: u64, data: &[u8]) -> Result<()> {
        if data.is_empty() {
            return Ok(());
        }
        if offset != self.written {
            return Err(invalid_data("non-sequential audio cache write"));
        }
        let end = offset.checked_add(data.len() as u64).ok_or_else(|| invalid_data("audio cache offset overflow"))?;
        if end > self.total {
            return Err(invalid_data("audio cache write past the end"));
        }
        let file = self.file.as_mut().ok_or_else(|| invalid_data("audio cache writer finished"))?;
        file.write_all(data)?;
        self.written = end;
        if self.written == self.total {
            self.finish()?;
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<()> {
        if let Some(mut file) = self.file.take() {
            file.flush()?;
        }
        let gain = serde_json::to_string(&json!({ "gain_db": self.gain_db }))
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
        paths::write_private(&self.sidecar, &gain)?;
        if let Err(err) = fs::rename(&self.part, &self.final_path) {
            fs::remove_file(&self.sidecar).ok();
            return Err(err.into());
        }
        self.finished = true;
        let _guard = self.evict.lock().unwrap();
        let active = self.downloads.lock().unwrap();
        evict_lru(&self.dir, self.limit.load(Ordering::Relaxed), &active);
        Ok(())
    }
}

impl Drop for AudioWriter {
    fn drop(&mut self) {
        if !self.finished {
            self.file.take();
            fs::remove_file(&self.part).ok();
            fs::remove_file(&self.sidecar).ok();
        }
    }
}

struct InFlightGuard {
    downloads: Arc<Mutex<HashSet<String>>>,
    track_id: String,
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if let Ok(mut downloads) = self.downloads.lock() {
            downloads.remove(&self.track_id);
        }
    }
}

struct PartialFile {
    path: PathBuf,
}

impl Drop for PartialFile {
    fn drop(&mut self) {
        fs::remove_file(&self.path).ok();
    }
}

#[allow(clippy::too_many_arguments)]
async fn download_audio(
    http: &reqwest::Client,
    dir: &Path,
    name: &str,
    url: &str,
    user_agent: Option<&str>,
    ext: &str,
    gain_db: f64,
    evict: &Mutex<()>,
    limit: &Arc<AtomicU64>,
    downloads: &Mutex<HashSet<String>>,
) -> Result<()> {
    fs::create_dir_all(dir)?;
    let final_path = dir.join(format!("{name}.{ext}"));
    let part_path = dir.join(format!("{name}.{ext}.part"));
    let partial = PartialFile { path: part_path.clone() };
    {
        let mut file = File::create(&part_path)?;
        fetch_ranges(http, url, user_agent, &mut file).await?;
        file.flush()?;
    }
    let sidecar = dir.join(format!("{name}.json"));
    let gain = serde_json::to_string(&json!({ "gain_db": gain_db }))
        .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;
    paths::write_private(&sidecar, &gain)?;
    if let Err(err) = fs::rename(&part_path, &final_path) {
        fs::remove_file(&sidecar).ok();
        return Err(err.into());
    }
    drop(partial);
    let _guard = evict.lock().unwrap();
    let active = downloads.lock().unwrap();
    evict_lru(dir, limit.load(Ordering::Relaxed), &active);
    Ok(())
}

async fn fetch_ranges(http: &reqwest::Client, url: &str, user_agent: Option<&str>, file: &mut File) -> Result<()> {
    let mut start: u64 = 0;
    let mut total: Option<u64> = None;
    loop {
        let end = start + CHUNK_SIZE - 1;
        let mut request = http.get(url).header(reqwest::header::RANGE, format!("bytes={start}-{end}"));
        if let Some(agent) = user_agent {
            request = request.header(reqwest::header::USER_AGENT, agent);
        }
        let response = request.send().await?.error_for_status()?;
        let status = response.status();
        if start == 0 && status == reqwest::StatusCode::OK {
            let bytes = response.bytes().await?;
            file.write_all(&bytes)?;
            return Ok(());
        }
        if status != reqwest::StatusCode::PARTIAL_CONTENT {
            return Err(invalid_data("unexpected HTTP status for ranged audio request"));
        }
        if total.is_none() {
            total = response
                .headers()
                .get(reqwest::header::CONTENT_RANGE)
                .and_then(|value| value.to_str().ok())
                .and_then(content_range_total);
        }
        let bytes = response.bytes().await?;
        if bytes.is_empty() {
            return Ok(());
        }
        file.write_all(&bytes)?;
        start += bytes.len() as u64;
        match total {
            Some(total) if start >= total => return Ok(()),
            Some(_) => {}
            None if (bytes.len() as u64) < CHUNK_SIZE => return Ok(()),
            None => {}
        }
    }
}

fn content_range_total(header: &str) -> Option<u64> {
    header.rsplit_once('/').and_then(|(_, total)| total.trim().parse().ok())
}

fn invalid_data(message: &str) -> Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message).into()
}

fn directory_size(dir: &Path) -> u64 {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|entry| entry.metadata().ok())
                .filter(|meta| meta.is_file())
                .map(|meta| meta.len())
                .sum()
        })
        .unwrap_or(0)
}

fn touch(path: &Path) {
    if let Ok(file) = fs::OpenOptions::new().write(true).open(path) {
        file.set_modified(SystemTime::now()).ok();
    }
}

fn read_gain(path: &Path) -> Option<f64> {
    let raw = fs::read_to_string(path).ok()?;
    let value: Value = serde_json::from_str(&raw).ok()?;
    value.get("gain_db")?.as_f64()
}

fn audio_ext(url: &str) -> &'static str {
    let mime = Url::parse(url)
        .ok()
        .and_then(|url| url.query_pairs().find(|(key, _)| key == "mime").map(|(_, value)| value.into_owned()))
        .unwrap_or_default();
    ext_from_mime(&mime)
}

fn ext_from_mime(mime: &str) -> &'static str {
    if mime.contains("webm") {
        "webm"
    } else if mime.contains("mp4") || mime.contains("m4a") {
        "m4a"
    } else {
        "webm"
    }
}

fn safe_name(track_id: &str) -> String {
    let name: String =
        track_id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    if name.is_empty() { "_".into() } else { name }
}

fn is_audio_file(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| AUDIO_EXTENSIONS.contains(&ext) || ext == "part")
}

fn cleanup_stale_parts(dir: &Path, max_age: Duration) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("part") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let modified = meta.modified().unwrap_or(UNIX_EPOCH);
        if now.duration_since(modified).unwrap_or_default() >= max_age && fs::remove_file(&path).is_ok() {
            remove_sidecar_for(&path);
        }
    }
}

fn remove_sidecar_for(path: &Path) {
    let is_part = path.extension().and_then(|ext| ext.to_str()) == Some("part");
    if is_part {
        let audio = path.with_extension("");
        if !audio.exists() {
            fs::remove_file(audio.with_extension("json")).ok();
        }
    } else {
        fs::remove_file(path.with_extension("json")).ok();
    }
}

fn evict_lru(dir: &Path, limit: u64, active: &HashSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let active_names: HashSet<String> = active.iter().map(|id| safe_name(id)).collect();
    let mut total = 0u64;
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !is_audio_file(&path) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let len = meta.len();
        total = total.saturating_add(len);
        if !is_active_part(&path, &active_names) {
            files.push((meta.modified().unwrap_or(UNIX_EPOCH), len, path));
        }
    }
    if total <= limit {
        return;
    }
    files.sort_by_key(|(modified, _, _)| *modified);
    for (_, len, path) in files {
        if total <= limit {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
            remove_sidecar_for(&path);
        }
    }
}

fn is_active_part(path: &Path, active_names: &HashSet<String>) -> bool {
    if path.extension().and_then(|ext| ext.to_str()) != Some("part") {
        return false;
    }
    let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    let Some(name) = Path::new(stem).file_stem().and_then(|stem| stem.to_str()) else {
        return false;
    };
    active_names.contains(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ytm-disk-cache-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn entry(url: &str, expires_at: u64) -> Value {
        json!({ "url": url, "user_agent": "ua", "gain_db": -1.5, "expires_at": expires_at })
    }

    #[test]
    fn url_cache_prunes_expired_entries() {
        let dir = temp_dir("url-expiry");
        let cache = UrlCache::new(dir.clone());
        let now = unix_now();
        let entries = json!({
            "old": entry("https://old", now.saturating_sub(10)),
            "fresh": entry("https://fresh", now + 3600),
        });
        fs::write(dir.join("urls.json"), entries.to_string()).unwrap();

        assert!(cache.load("old").is_none());
        let raw = fs::read_to_string(dir.join("urls.json")).unwrap();
        let remaining: Value = serde_json::from_str(&raw).unwrap();
        assert!(remaining.get("old").is_none());
        assert!(remaining.get("fresh").is_some());

        let fresh = cache.load("fresh").unwrap();
        assert_eq!(fresh.url, "https://fresh");
        assert_eq!(fresh.user_agent.as_deref(), Some("ua"));
        assert_eq!(fresh.gain_db, -1.5);
        assert!(fresh.expires > Instant::now());

        cache.clear().unwrap();
        assert!(!dir.join("urls.json").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn url_cache_saves_stream_expiry() {
        let dir = temp_dir("url-save");
        let cache = UrlCache::new(dir.clone());
        let stream = Stream {
            url: "https://example/audio?mime=audio%2Fwebm".into(),
            user_agent: Some("agent".into()),
            gain_db: -2.0,
            expires: Instant::now() + Duration::from_secs(120),
        };
        cache.save("track", &stream).unwrap();
        let loaded = cache.load("track").unwrap();
        assert_eq!(loaded.url, stream.url);
        assert_eq!(loaded.user_agent, stream.user_agent);
        assert_eq!(loaded.gain_db, stream.gain_db);
        let remaining = loaded.expires.saturating_duration_since(Instant::now());
        assert!(remaining > Duration::from_secs(100) && remaining <= Duration::from_secs(120));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn detects_audio_extension_from_mime_param() {
        assert_eq!(
            audio_ext("https://r1.googlevideo.com/videoplayback?itag=251&mime=audio%2Fwebm%3B+codecs%3D%22opus%22"),
            "webm"
        );
        assert_eq!(audio_ext("https://r1.googlevideo.com/videoplayback?mime=audio%2Fmp4&itag=140"), "m4a");
        assert_eq!(ext_from_mime("audio/webm; codecs=\"opus\""), "webm");
        assert_eq!(ext_from_mime("audio/mp4; codecs=\"mp4a.40.2\""), "m4a");
    }

    #[test]
    fn evicts_least_recently_used_audio_files() {
        let dir = temp_dir("lru");
        for (name, age) in [("old", 1u64), ("middle", 2), ("new", 3)] {
            let path = dir.join(format!("{name}.webm"));
            fs::write(&path, vec![0u8; 100]).unwrap();
            let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(age)).unwrap();
        }
        fs::write(dir.join("old.json"), "{\"gain_db\":0}").unwrap();
        let part = dir.join("stray.part");
        fs::write(&part, vec![0u8; 120]).unwrap();
        let file = fs::OpenOptions::new().write(true).open(&part).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1)).unwrap();

        evict_lru(&dir, 250, &HashSet::new());

        assert!(!dir.join("old.webm").exists());
        assert!(!dir.join("old.json").exists());
        assert!(!dir.join("stray.part").exists());
        assert!(dir.join("middle.webm").exists());
        assert!(dir.join("new.webm").exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn changing_the_cache_cap_evicts_above_it_and_clears_usage() {
        let dir = temp_dir("cap-change");
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let cache =
            DiskCache::new(runtime.handle().clone(), reqwest::Client::new(), dir.join("urls"), dir.join("audio"));
        let audio = dir.join("audio");
        fs::create_dir_all(&audio).unwrap();
        for (name, size, age) in [("a", 100u64, 1u64), ("b", 100, 2), ("c", 100, 3)] {
            let path = audio.join(format!("{name}.webm"));
            fs::write(&path, vec![0u8; size as usize]).unwrap();
            let file = fs::OpenOptions::new().write(true).open(&path).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(age)).unwrap();
        }
        assert_eq!(cache.audio_usage(), 300);
        cache.set_audio_limit(250);
        assert_eq!(cache.audio_usage(), 200);
        assert!(!audio.join("a.webm").exists(), "oldest file evicted");
        cache.set_audio_limit(150);
        assert_eq!(cache.audio_usage(), 100);
        assert!(audio.join("c.webm").exists(), "newest file kept");
        cache.clear_audio().unwrap();
        assert_eq!(cache.audio_usage(), 0);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn failed_download_leaves_no_part_file() {
        let dir = temp_dir("part-cleanup");
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = thread::spawn(move || {
            for attempt in 0..2 {
                let Ok((mut socket, _)) = listener.accept() else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let _ = std::io::Read::read(&mut socket, &mut buf);
                let response: &[u8] = if attempt == 0 {
                    b"HTTP/1.1 206 Partial Content\r\nContent-Range: bytes 0-2/5\r\nContent-Length: 3\r\nConnection: close\r\n\r\nabc"
                } else {
                    b"HTTP/1.1 500 Internal Server Error\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                };
                let _ = std::io::Write::write_all(&mut socket, response);
            }
        });
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let http = reqwest::Client::new();
        let url = format!("http://{addr}/audio");
        let limit = Arc::new(AtomicU64::new(DEFAULT_AUDIO_CACHE_LIMIT));
        let evict = Mutex::new(());
        let active = Mutex::new(HashSet::new());
        let result =
            runtime.block_on(download_audio(&http, &dir, "track", &url, None, "webm", -1.0, &evict, &limit, &active));
        assert!(result.is_err());
        let leftovers: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|entry| entry.path()).collect();
        assert!(leftovers.is_empty(), "leftovers: {leftovers:?}");
        server.join().unwrap();
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn stale_part_files_are_removed_at_startup_and_fresh_ones_kept() {
        let dir = temp_dir("stale-parts");
        let audio = dir.join("audio");
        fs::create_dir_all(&audio).unwrap();
        let stale = audio.join("stale.webm.part");
        let fresh = audio.join("fresh.webm.part");
        fs::write(&stale, vec![0u8; 10]).unwrap();
        fs::write(&fresh, vec![0u8; 10]).unwrap();
        fs::write(audio.join("stale.json"), "{\"gain_db\":0}").unwrap();
        let old = SystemTime::now() - Duration::from_secs(2 * 60 * 60);
        fs::OpenOptions::new().write(true).open(&stale).unwrap().set_modified(old).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let _cache = DiskCache::new(runtime.handle().clone(), reqwest::Client::new(), dir.join("urls"), audio.clone());
        assert!(!stale.exists());
        assert!(!audio.join("stale.json").exists());
        assert!(fresh.exists());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn eviction_keeps_active_part_files_and_removes_their_url_entry() {
        let dir = temp_dir("active-part");
        let audio = AudioCache::new(
            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().handle().clone(),
            reqwest::Client::new(),
            dir.join("audio"),
        );
        fs::create_dir_all(&audio.dir).unwrap();
        let mut writer = audio.begin_write("playing", "webm", 0.0, 100).unwrap();
        writer.write(0, &[1u8; 50]).unwrap();
        let part = audio.dir.join("playing.webm.part");
        let file = fs::OpenOptions::new().write(true).open(&part).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1)).unwrap();
        drop(file);
        let old = audio.dir.join("old.webm");
        fs::write(&old, vec![0u8; 100]).unwrap();
        let file = fs::OpenOptions::new().write(true).open(&old).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(2)).unwrap();
        drop(file);

        audio.set_limit(120);
        assert!(part.is_file(), "the active writer's part file must survive eviction");
        assert!(!old.exists(), "completed files are evicted first");

        writer.write(50, &[2u8; 50]).unwrap();
        assert!(audio.path("playing").is_some());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn url_cache_removes_a_stale_entry() {
        let dir = temp_dir("url-remove");
        let cache = UrlCache::new(dir.clone());
        let now = unix_now();
        fs::write(
            dir.join("urls.json"),
            json!({
                "stale": entry("https://stale", now + 3600),
                "keep": entry("https://keep", now + 3600),
            })
            .to_string(),
        )
        .unwrap();
        cache.remove("stale").unwrap();
        let remaining: Value = serde_json::from_str(&fs::read_to_string(dir.join("urls.json")).unwrap()).unwrap();
        assert!(remaining.get("stale").is_none());
        assert!(remaining.get("keep").is_some());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn url_cache_writes_a_private_file_without_leaving_temp_files() {
        let dir = temp_dir("url-private");
        let cache = UrlCache::new(dir.clone());
        let stream = Stream {
            url: "https://example/audio?mime=audio%2Fwebm".into(),
            user_agent: None,
            gain_db: 0.0,
            expires: Instant::now() + Duration::from_secs(60),
        };
        cache.save("track", &stream).unwrap();
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["urls.json".to_owned()]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = fs::metadata(dir.join("urls.json")).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        fs::remove_dir_all(&dir).unwrap();
    }
}
