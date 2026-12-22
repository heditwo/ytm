use std::fs::OpenOptions;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use tokio::runtime::Handle;

use crate::{Error, Result};

/// The largest cached thumbnail folder may grow to.
const THUMBS_LIMIT_BYTES: u64 = 200 * 1024 * 1024;
/// A trim brings the folder down to this size, so it does not rescan on every write.
const THUMBS_TRIM_BYTES: u64 = 160 * 1024 * 1024;
/// The largest artwork response body accepted.
const MAX_ARTWORK_BYTES: usize = 8 * 1024 * 1024;

struct ThumbsState {
    bytes: Option<u64>,
}

/// Album art, cached on disk so a list shows its covers without the network after the first time.
pub struct Artwork {
    rt: Handle,
    http: reqwest::Client,
    dir: PathBuf,
    offline_dir: PathBuf,
    thumbs: Mutex<ThumbsState>,
}

impl Artwork {
    pub(crate) fn new(rt: Handle, http: reqwest::Client, dir: PathBuf, offline_dir: PathBuf) -> Self {
        Self { rt, http, dir, offline_dir, thumbs: Mutex::new(ThumbsState { bytes: None }) }
    }

    /// The encoded image at `url`.
    pub fn fetch(&self, url: &str) -> Result<Vec<u8>> {
        let key = cache_key(url);
        if let Ok(bytes) = std::fs::read(self.offline_dir.join(&key)) {
            return Ok(bytes);
        }
        let path = self.dir.join(&key);
        if let Ok(bytes) = std::fs::read(&path) {
            touch(&path);
            return Ok(bytes);
        }
        let bytes = self.rt.block_on(fetch_body(&self.http, url))?;
        std::fs::create_dir_all(&self.dir)?;
        std::fs::write(&path, &bytes)?;
        touch(&path);
        self.record_write(bytes.len() as u64);
        Ok(bytes)
    }

    fn record_write(&self, len: u64) {
        let Ok(mut state) = self.thumbs.lock() else { return };
        let bytes = match state.bytes {
            Some(bytes) => bytes.saturating_add(len),
            None => directory_bytes(&self.dir),
        };
        if bytes > THUMBS_LIMIT_BYTES {
            state.bytes = Some(trim_dir(&self.dir, THUMBS_LIMIT_BYTES, THUMBS_TRIM_BYTES));
        } else {
            state.bytes = Some(bytes);
        }
    }
}

async fn fetch_body(http: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    let mut response = http.get(url).send().await?.error_for_status()?;
    if response.content_length().is_some_and(|len| len > MAX_ARTWORK_BYTES as u64) {
        return Err(invalid_data("artwork response is too large"));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        push_limited(&mut bytes, &chunk, MAX_ARTWORK_BYTES)?;
    }
    Ok(bytes)
}

fn push_limited(bytes: &mut Vec<u8>, chunk: &[u8], limit: usize) -> Result<()> {
    if bytes.len().saturating_add(chunk.len()) > limit {
        return Err(invalid_data("artwork response is too large"));
    }
    bytes.extend_from_slice(chunk);
    Ok(())
}

fn invalid_data(message: &str) -> Error {
    std::io::Error::new(ErrorKind::InvalidData, message).into()
}

fn touch(path: &Path) {
    if let Ok(file) = OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn directory_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .filter_map(|entry| entry.metadata().ok())
        .filter(|meta| meta.is_file())
        .map(|meta| meta.len())
        .sum()
}

fn trim_dir(dir: &Path, limit: u64, target: u64) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut files: Vec<(PathBuf, SystemTime, u64)> = entries
        .flatten()
        .filter_map(|entry| {
            let meta = entry.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            Some((entry.path(), meta.modified().unwrap_or(UNIX_EPOCH), meta.len()))
        })
        .collect();
    let total: u64 = files.iter().map(|(_, _, len)| *len).sum();
    if total <= limit {
        return total;
    }
    files.sort_by_key(|(_, modified, _)| *modified);
    let mut remaining = total;
    for (path, _, len) in files {
        if remaining <= target {
            break;
        }
        if std::fs::remove_file(&path).is_ok() {
            remaining = remaining.saturating_sub(len);
        }
    }
    remaining
}

pub(crate) fn cache_key(url: &str) -> String {
    let mut hasher = DefaultHasher::new();
    url.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp_dir(name: &str) -> PathBuf {
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |time| time.as_nanos());
        let dir = std::env::temp_dir().join(format!("ytm-artwork-{name}-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_file(dir: &Path, name: &str, len: usize, age_secs: u64) {
        let path = dir.join(name);
        std::fs::write(&path, vec![0u8; len]).unwrap();
        let file = OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000 + age_secs)).unwrap();
    }

    #[test]
    fn trims_oldest_thumbnails_until_under_target() {
        let dir = temp_dir("trim");
        write_file(&dir, "old", 100, 100);
        write_file(&dir, "middle", 100, 200);
        write_file(&dir, "new", 100, 300);
        let remaining = trim_dir(&dir, 250, 150);
        assert!(remaining <= 150);
        assert!(!dir.join("old").exists());
        assert!(!dir.join("middle").exists());
        assert!(dir.join("new").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn trim_keeps_small_folders_untouched() {
        let dir = temp_dir("small");
        write_file(&dir, "a", 100, 10);
        assert_eq!(trim_dir(&dir, 1000, 800), 100);
        assert!(dir.join("a").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn limits_artwork_response_size() {
        let mut bytes = Vec::new();
        push_limited(&mut bytes, &[1, 2, 3], 4).unwrap();
        assert!(push_limited(&mut bytes, &[4, 5], 4).is_err());
        assert_eq!(bytes, [1, 2, 3]);
    }
}
