use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;

use tokio::runtime::Handle;

use crate::Result;

/// Album art, cached on disk so a list shows its covers without the network after the first time.
pub struct Artwork {
    rt: Handle,
    http: reqwest::Client,
    dir: PathBuf,
}

impl Artwork {
    pub(crate) fn new(rt: Handle, http: reqwest::Client, dir: PathBuf) -> Self {
        Self { rt, http, dir }
    }

    /// The encoded image at `url`.
    pub fn fetch(&self, url: &str) -> Result<Vec<u8>> {
        let path = self.dir.join(cache_key(url));
        if let Ok(bytes) = std::fs::read(&path) {
            return Ok(bytes);
        }
        let bytes = self.rt.block_on(async { self.http.get(url).send().await?.error_for_status()?.bytes().await })?;
        std::fs::write(&path, &bytes)?;
        Ok(bytes.to_vec())
    }
}

fn cache_key(url: &str) -> String {
    let mut hasher = DefaultHasher::new();
    url.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}
