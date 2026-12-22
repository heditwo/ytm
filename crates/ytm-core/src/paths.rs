use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::{Error, Result};

/// Where ytm keeps its files: `~/.local/share/ytm` and `~/.cache/ytm` on Linux,
/// `%LOCALAPPDATA%\ytm` on Windows. Local, not roaming, because the session must not follow
/// the user to other machines.
#[derive(Debug, Clone)]
pub(crate) struct Paths {
    /// Long-lived state: the library database, the session, rustypipe's cache.
    data: PathBuf,
    /// Anything that can be fetched again: album art, preprocessed players.
    cache: PathBuf,
}

impl Paths {
    pub(crate) fn resolve() -> Result<Self> {
        let data = dirs::data_local_dir().ok_or(Error::NoDirectory("data"))?.join("ytm");
        // Windows has one local app data folder for both.
        let cache = if cfg!(windows) {
            data.join("cache")
        } else {
            dirs::cache_dir().ok_or(Error::NoDirectory("cache"))?.join("ytm")
        };
        let paths = Self { data, cache };
        fs::create_dir_all(&paths.data)?;
        fs::create_dir_all(paths.thumbnails())?;
        paths.remove_legacy_files();
        Ok(paths)
    }

    pub(crate) fn data(&self) -> &Path {
        &self.data
    }

    pub(crate) fn library_db(&self) -> PathBuf {
        self.data.join("library.db")
    }

    /// Volume, mute and other user preferences.
    pub(crate) fn settings(&self) -> PathBuf {
        self.data.join("settings.json")
    }

    /// rustypipe writes its cache, including the session cookie, here.
    pub(crate) fn rustypipe_cache(&self) -> PathBuf {
        self.data.join("rustypipe_cache.json")
    }

    /// The session as cookies.txt, for yt-dlp.
    pub(crate) fn cookies_txt(&self) -> PathBuf {
        self.data.join("cookies.txt")
    }

    /// The private browser profile of the sign-in window.
    pub(crate) fn sign_in_profile(&self) -> PathBuf {
        self.data.join("sign-in-browser")
    }

    pub(crate) fn thumbnails(&self) -> PathBuf {
        self.cache.join("thumbs")
    }

    /// YouTube players, preprocessed for the challenge engine.
    pub(crate) fn challenges(&self) -> PathBuf {
        self.cache.join("players")
    }

    /// Resolved stream URLs persisted until YouTube expires them.
    pub(crate) fn stream_cache(&self) -> PathBuf {
        self.cache.join("streams")
    }

    /// Downloaded audio files played without the network.
    pub(crate) fn audio_cache(&self) -> PathBuf {
        self.cache.join("audio")
    }

    /// The last home page and saved collections, for an instant first paint.
    pub(crate) fn discover_cache(&self) -> PathBuf {
        self.cache.join("discover")
    }

    /// The Explore and genre pages, for an instant first paint.
    pub(crate) fn explore_cache(&self) -> PathBuf {
        self.cache.join("explore")
    }

    /// Lyrics text per track.
    pub(crate) fn lyrics_cache(&self) -> PathBuf {
        self.cache.join("lyrics")
    }

    /// Files from earlier versions: a browser profile to take the session from at each start,
    /// and the snapshot of a PO token generator.
    fn remove_legacy_files(&self) {
        remove_if_exists(&self.data.join("sign-in-browser.txt")).ok();
        remove_if_exists(&self.cache.join("botguard-snapshot.bin")).ok();
    }
}

/// Writes a file that only the owner can read. On Unix it is created with mode 600, so it is
/// never readable by others; on Windows the per-user app data folder already restricts it.
pub(crate) fn write_private(path: &Path, contents: &str) -> Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path)?;
    restrict_to_owner(path)?;
    file.write_all(contents.as_bytes())?;
    Ok(())
}

/// Makes an existing file owner-only on Unix. A no-op on Windows; see [`write_private`].
pub(crate) fn restrict_to_owner(path: &Path) -> Result<()> {
    #[cfg(unix)]
    if path.exists() {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

pub(crate) fn remove_if_exists(path: &Path) -> Result<()> {
    let removed = if path.is_dir() { fs::remove_dir_all(path) } else { fs::remove_file(path) };
    match removed {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => Err(err.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_private_files() {
        let dir = std::env::temp_dir().join(format!("ytm-paths-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secret");
        fs::write(&path, "old").unwrap();
        write_private(&path, "new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        remove_if_exists(&dir).unwrap();
        assert!(!dir.exists());
    }
}
