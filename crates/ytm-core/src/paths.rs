use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};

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
        ensure_private_dir(&paths.data)?;
        ensure_private_dir(&paths.cache)?;
        fs::create_dir_all(paths.thumbnails())?;
        paths.remove_legacy_files();
        restrict_existing_once(&paths)?;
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

    /// The Library page's sections, for an instant first paint.
    pub(crate) fn library_cache(&self) -> PathBuf {
        self.cache.join("library")
    }

    /// Lyrics text per track.
    pub(crate) fn lyrics_cache(&self) -> PathBuf {
        self.cache.join("lyrics")
    }

    /// Pinned downloads and their metadata, kept until removed.
    pub(crate) fn downloads(&self) -> PathBuf {
        self.data.join("downloads")
    }

    /// Cover art kept with pinned downloads for offline display.
    pub(crate) fn downloads_covers(&self) -> PathBuf {
        self.downloads().join("covers")
    }

    /// Removes cached audio, stream URLs and thumbnails. The session, settings and library stay.
    pub(crate) fn clear_cache(&self) -> Result<()> {
        clear_cache_subdirs(&self.cache)
    }

    /// Files from earlier versions: a browser profile to take the session from at each start,
    /// and the snapshot of a PO token generator.
    fn remove_legacy_files(&self) {
        remove_if_exists(&self.data.join("sign-in-browser.txt")).ok();
        remove_if_exists(&self.cache.join("botguard-snapshot.bin")).ok();
    }

    /// Tightens permissions on files written by earlier versions: owner-only data files and
    /// directories, and owner-only trees for personalised caches and download metadata.
    fn restrict_existing(&self) -> Result<()> {
        for path in [self.library_db(), self.settings(), self.rustypipe_cache(), self.cookies_txt()] {
            restrict_to_owner(&path)?;
        }
        for suffix in ["-wal", "-shm"] {
            restrict_to_owner(&with_suffix(&self.library_db(), suffix))?;
        }
        for dir in [
            self.discover_cache(),
            self.explore_cache(),
            self.library_cache(),
            self.lyrics_cache(),
            self.stream_cache(),
            self.downloads(),
        ] {
            restrict_tree_to_owner(&dir)?;
        }
        let profile = self.sign_in_profile();
        if profile.exists() {
            ensure_private_dir(&profile)?;
        }
        Ok(())
    }
}

/// Runs the full permission sweep once per process; later path lookups stay cheap.
fn restrict_existing_once(paths: &Paths) -> Result<()> {
    static SWEPT: OnceLock<()> = OnceLock::new();
    if SWEPT.get().is_none() {
        paths.restrict_existing()?;
        let _ = SWEPT.set(());
    }
    Ok(())
}

/// Empties the cache subfolders the Settings page's Clear cache button owns. Other caches and
/// every file in the data folder, including the session, are left alone.
pub(crate) fn clear_cache_subdirs(cache: &Path) -> Result<()> {
    for name in ["audio", "streams", "thumbs"] {
        remove_children(&cache.join(name))?;
    }
    Ok(())
}

fn remove_children(dir: &Path) -> Result<()> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let removed = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
        match removed {
            Err(err) if err.kind() != std::io::ErrorKind::NotFound => return Err(err.into()),
            _ => {}
        }
    }
    Ok(())
}

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Creates a directory and makes it owner-only (0700) on Unix.
pub(crate) fn ensure_private_dir(path: &Path) -> Result<()> {
    fs::create_dir_all(path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

/// Writes a file that only the owner can read, atomically. On Unix it is created with mode 600,
/// so it is never readable by others; on Windows the per-user app data folder already restricts
/// it.
pub(crate) fn write_private(path: &Path, contents: &str) -> Result<()> {
    write_atomic_impl(path, contents, true)
}

fn write_atomic_impl(path: &Path, contents: &str, private: bool) -> Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let temp = temp_path(path);
    let result = (|| -> Result<()> {
        let mut options = OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        if private {
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(contents.as_bytes())?;
        drop(file);
        fs::rename(&temp, path)?;
        if private {
            restrict_to_owner(path)?;
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn temp_path(path: &Path) -> PathBuf {
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_else(|| "ytm".into());
    let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    path.with_file_name(format!(".{name}.tmp-{}-{counter}", std::process::id()))
}

/// Makes an existing file owner-only on Unix. A no-op on Windows; see [`write_private`].
pub(crate) fn restrict_to_owner(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        match fs::symlink_metadata(path) {
            Ok(meta) if meta.file_type().is_file() => {
                fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// Makes a directory tree owner-only: directories 0700, files 0600. Symlinks are skipped.
pub(crate) fn restrict_tree_to_owner(dir: &Path) -> Result<()> {
    let meta = match fs::symlink_metadata(dir) {
        Ok(meta) => meta,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    if meta.file_type().is_symlink() {
        return Ok(());
    }
    if !meta.is_dir() {
        return restrict_to_owner(dir);
    }
    ensure_private_dir(dir)?;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let Ok(meta) = fs::symlink_metadata(&path) else { continue };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            restrict_tree_to_owner(&path)?;
        } else if meta.is_file() {
            restrict_to_owner(&path)?;
        }
    }
    Ok(())
}

pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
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
    fn clearing_the_cache_keeps_the_session_and_unrelated_caches() {
        let root = std::env::temp_dir().join(format!("ytm-paths-clear-test-{}", std::process::id()));
        let data = root.join("data");
        let cache = root.join("cache");
        for dir in [cache.join("audio"), cache.join("streams"), cache.join("thumbs"), cache.join("lyrics")] {
            fs::create_dir_all(dir).unwrap();
        }
        fs::create_dir_all(&data).unwrap();
        fs::write(cache.join("audio/a.webm"), "audio").unwrap();
        fs::write(cache.join("audio/a.json"), "{}").unwrap();
        fs::write(cache.join("streams/urls.json"), "{}").unwrap();
        fs::write(cache.join("thumbs/cover.jpg"), "thumb").unwrap();
        fs::write(cache.join("lyrics/song.json"), "{}").unwrap();
        fs::write(data.join("cookies.txt"), "session").unwrap();
        fs::write(data.join("rustypipe_cache.json"), "session").unwrap();
        fs::write(data.join("settings.json"), "{}").unwrap();

        clear_cache_subdirs(&cache).unwrap();

        assert_eq!(fs::read_dir(cache.join("audio")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(cache.join("streams")).unwrap().count(), 0);
        assert_eq!(fs::read_dir(cache.join("thumbs")).unwrap().count(), 0);
        assert!(cache.join("lyrics/song.json").exists());
        assert_eq!(fs::read_to_string(data.join("cookies.txt")).unwrap(), "session");
        assert_eq!(fs::read_to_string(data.join("rustypipe_cache.json")).unwrap(), "session");
        assert!(data.join("settings.json").exists());
        fs::remove_dir_all(&root).unwrap();
    }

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

    #[test]
    fn write_private_is_atomic_and_leaves_no_temp_files() {
        let dir = std::env::temp_dir().join(format!("ytm-paths-atomic-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secret.json");
        fs::write(&path, "old").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        }
        write_private(&path, "first").unwrap();
        write_private(&path, "second").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "second");
        let names: Vec<String> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["secret.json".to_owned()]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn ensures_private_directories_and_restricts_existing_data() {
        let root = std::env::temp_dir().join(format!("ytm-paths-perms-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let paths = Paths { data: root.join("data"), cache: root.join("cache") };
        fs::create_dir_all(paths.data()).unwrap();
        fs::create_dir_all(paths.discover_cache()).unwrap();
        fs::create_dir_all(paths.stream_cache()).unwrap();
        fs::create_dir_all(paths.downloads()).unwrap();
        fs::write(paths.library_db(), b"db").unwrap();
        fs::write(paths.settings(), "{}").unwrap();
        fs::write(paths.cookies_txt(), "cookie").unwrap();
        fs::write(paths.discover_cache().join("home.json"), "{}").unwrap();
        fs::write(paths.stream_cache().join("urls.json"), "{}").unwrap();
        fs::write(paths.downloads().join("collections.json"), "{}").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for path in [paths.data(), &paths.discover_cache(), &paths.stream_cache(), &paths.downloads()] {
                fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
            }
            for path in [
                paths.library_db(),
                paths.settings(),
                paths.cookies_txt(),
                paths.discover_cache().join("home.json"),
                paths.stream_cache().join("urls.json"),
                paths.downloads().join("collections.json"),
            ] {
                fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            }
        }

        ensure_private_dir(&paths.data).unwrap();
        ensure_private_dir(&paths.cache).unwrap();
        paths.restrict_existing().unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for dir in [paths.data(), &paths.cache, &paths.discover_cache(), &paths.stream_cache(), &paths.downloads()]
            {
                assert_eq!(fs::metadata(dir).unwrap().permissions().mode() & 0o777, 0o700, "{}", dir.display());
            }
            for file in [
                paths.library_db(),
                paths.settings(),
                paths.cookies_txt(),
                paths.discover_cache().join("home.json"),
                paths.stream_cache().join("urls.json"),
                paths.downloads().join("collections.json"),
            ] {
                assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600, "{}", file.display());
            }
        }
        fs::remove_dir_all(&root).unwrap();
    }
}
