use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

use crate::{Error, Result};

/// Where ytm keeps its files, following the XDG base directories.
#[derive(Debug, Clone)]
pub(crate) struct Paths {
    /// Long-lived state: the library database, the session, rustypipe's cache.
    data: PathBuf,
    /// Anything that can be fetched again: album art, the botguard snapshot.
    cache: PathBuf,
}

impl Paths {
    pub(crate) fn resolve() -> Result<Self> {
        let data = dirs::data_dir().ok_or(Error::NoDirectory("data"))?.join("ytm");
        let cache = dirs::cache_dir().ok_or(Error::NoDirectory("cache"))?.join("ytm");
        let paths = Self { data, cache };
        fs::create_dir_all(&paths.data)?;
        fs::create_dir_all(paths.thumbnails())?;
        Ok(paths)
    }

    pub(crate) fn data(&self) -> &Path {
        &self.data
    }

    pub(crate) fn library_db(&self) -> PathBuf {
        self.data.join("library.db")
    }

    /// rustypipe writes its cache, including the session cookie, here.
    pub(crate) fn rustypipe_cache(&self) -> PathBuf {
        self.data.join("rustypipe_cache.json")
    }

    /// The session as cookies.txt, for yt-dlp.
    pub(crate) fn cookies_txt(&self) -> PathBuf {
        self.data.join("cookies.txt")
    }

    /// The browser to take the session from again at each start, if the user chose one.
    pub(crate) fn session_source(&self) -> PathBuf {
        self.data.join("sign-in-browser.txt")
    }

    /// The private browser profile of the sign-in window.
    pub(crate) fn sign_in_profile(&self) -> PathBuf {
        self.data.join("sign-in-browser")
    }

    pub(crate) fn thumbnails(&self) -> PathBuf {
        self.cache.join("thumbs")
    }

    pub(crate) fn botguard_snapshot(&self) -> PathBuf {
        self.cache.join("botguard-snapshot.bin")
    }
}

/// Writes a file that only the owner can read, without a moment where it is readable by others.
pub(crate) fn write_private(path: &Path, contents: &str) -> Result<()> {
    let mut file = OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(path)?;
    restrict_to_owner(path)?;
    file.write_all(contents.as_bytes())?;
    Ok(())
}

pub(crate) fn restrict_to_owner(path: &Path) -> Result<()> {
    if path.exists() {
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))?;
    }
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
    fn private_files_are_owner_only() {
        let dir = std::env::temp_dir().join(format!("ytm-paths-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("secret");
        fs::write(&path, "old").unwrap();
        write_private(&path, "new").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "new");
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        remove_if_exists(&dir).unwrap();
        assert!(!dir.exists());
    }
}
