//! Self-update from GitHub releases.
//! `YTM_UPDATE_URL` overrides the release URL (tests).

use std::cmp::Ordering;
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering as AtomicOrdering};

use reqwest::header::{ACCEPT, USER_AGENT};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::{Error, Result};
use crate::paths::{Paths, ensure_private_dir};

const DEFAULT_RELEASE_URL: &str = "https://api.github.com/repos/heditwo/ytm/releases/latest";
const UPDATE_URL_ENV: &str = "YTM_UPDATE_URL";
const SHA256SUMS: &str = "SHA256SUMS";
const USER_AGENT_VALUE: &str = concat!("ytm/", env!("CARGO_PKG_VERSION"));
const PROGRESS_CHUNK: usize = 64 * 1024;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub tag: String,
    pub notes_url: String,
    pub(crate) asset_name: String,
    pub(crate) asset_url: String,
    pub(crate) checksums_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMode {
    InPlace,
    NotifyOnly,
}

#[derive(Debug, Clone)]
pub struct Updates {
    http: reqwest::Client,
}

impl Updates {
    pub fn new() -> Self {
        Self { http: crate::client::http_client() }
    }

    pub(crate) fn with_http(http: reqwest::Client) -> Self {
        Self { http }
    }

    pub fn check(&self) -> Result<Option<Release>> {
        let url = release_url();
        let platform = Platform::current();
        let rt = runtime()?;
        let text = rt.block_on(fetch_text(&self.http, &url))?;
        parse_release_json(&text, current_version(), platform)
    }

    pub fn download_and_install(&self, release: &Release, progress: impl FnMut(u64, Option<u64>)) -> Result<()> {
        if install_mode() == InstallMode::NotifyOnly {
            return Err(Error::Update(format!(
                "read-only install; download {} from {}",
                release.version, release.notes_url
            )));
        }
        let exe = running_exe()?;
        let archive = self.download_verified_archive(release, progress)?;
        let result = install_archive(&archive, &exe);
        let _ = fs::remove_file(&archive);
        result
    }

    fn download_verified_archive(
        &self,
        release: &Release,
        mut progress: impl FnMut(u64, Option<u64>),
    ) -> Result<PathBuf> {
        let Some(checksums_url) = release.checksums_url.as_deref() else {
            return Err(Error::Update(format!("no {SHA256SUMS} asset in release {}", release.version)));
        };
        let dir = Paths::resolve()?.updates_cache();
        ensure_private_dir(&dir)?;
        let archive_path = temp_update_path(&dir);
        let result = (|| -> Result<()> {
            let rt = runtime()?;
            let sums = rt.block_on(fetch_text(&self.http, checksums_url))?;
            let expected = checksum_for(&sums, &release.asset_name)
                .ok_or_else(|| Error::Update(format!("no {SHA256SUMS} entry for {}", release.asset_name)))?;
            rt.block_on(download_file(&self.http, &release.asset_url, &archive_path, &mut progress))?;
            verify_sha256(&archive_path, &expected)?;
            Ok(())
        })();
        match result {
            Ok(()) => Ok(archive_path),
            Err(err) => {
                let _ = fs::remove_file(&archive_path);
                Err(err)
            }
        }
    }
}

impl Default for Updates {
    fn default() -> Self {
        Self::new()
    }
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

pub fn install_mode() -> InstallMode {
    #[cfg(target_os = "linux")]
    {
        let Ok(exe) = running_exe() else { return InstallMode::NotifyOnly };
        let writable = exe_writable(&exe) && exe.parent().is_some_and(dir_writable);
        linux_install_mode_for(&exe, writable)
    }
    #[cfg(windows)]
    {
        let Ok(exe) = running_exe() else { return InstallMode::NotifyOnly };
        let writable = exe.parent().is_some_and(dir_writable);
        windows_install_mode_for(writable)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        InstallMode::NotifyOnly
    }
}

pub fn restart() -> Result<()> {
    let exe = running_exe()?;
    let mut command = Command::new(&exe);
    command.args(std::env::args_os().skip(1)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    command.spawn().map(|_| ()).map_err(|err| Error::Update(format!("restart {}: {err}", exe.display())))
}

pub fn cleanup_old_files() {
    let Ok(exe) = running_exe() else { return };
    let Some(dir) = exe.parent() else { return };
    if let Err(err) = cleanup_old_files_in(dir) {
        #[cfg(windows)]
        {
            let _ = err;
            let dir = dir.to_path_buf();
            let _ = std::thread::Builder::new().name("ytm-old-cleanup".into()).spawn(move || {
                for _ in 0..100 {
                    std::thread::sleep(std::time::Duration::from_millis(100));
                    if cleanup_old_files_in(&dir).is_ok() {
                        return;
                    }
                }
            });
        }
        #[cfg(not(windows))]
        eprintln!("ytm: remove old update files: {err}");
    }
}

fn release_url() -> String {
    std::env::var(UPDATE_URL_ENV)
        .ok()
        .filter(|url| !url.trim().is_empty())
        .unwrap_or_else(|| DEFAULT_RELEASE_URL.to_owned())
}

fn running_exe() -> Result<PathBuf> {
    let exe = std::env::current_exe().map_err(|err| Error::Update(format!("no ytm executable: {err}")))?;
    #[cfg(target_os = "linux")]
    if let Some(path) = strip_deleted_exe(&exe) {
        return Ok(path);
    }
    Ok(exe)
}

/// On Linux, a replaced executable makes `/proc/self/exe` point to `<path> (deleted)`.
#[cfg(target_os = "linux")]
fn strip_deleted_exe(exe: &Path) -> Option<PathBuf> {
    let text = exe.to_str()?;
    let path = PathBuf::from(text.strip_suffix(" (deleted)")?);
    path.exists().then_some(path)
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Platform {
    LinuxX86_64,
    WindowsX86_64,
}

impl Platform {
    fn current() -> Option<Self> {
        #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
        {
            Some(Self::LinuxX86_64)
        }
        #[cfg(all(windows, target_arch = "x86_64"))]
        {
            Some(Self::WindowsX86_64)
        }
        #[cfg(not(any(all(target_os = "linux", target_arch = "x86_64"), all(windows, target_arch = "x86_64"))))]
        {
            None
        }
    }

    const fn asset_name(self) -> &'static str {
        match self {
            Self::LinuxX86_64 => "ytm-linux-x86_64.tar.gz",
            Self::WindowsX86_64 => "ytm-windows-x86_64.zip",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    major: u64,
    minor: u64,
    patch: u64,
    prerelease: Option<String>,
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}.{}", self.major, self.minor, self.patch)?;
        if let Some(pre) = &self.prerelease {
            write!(f, "-{pre}")?;
        }
        Ok(())
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        (self.major, self.minor, self.patch).cmp(&(other.major, other.minor, other.patch)).then_with(|| {
            match (&self.prerelease, &other.prerelease) {
                (None, None) => Ordering::Equal,
                (None, Some(_)) => Ordering::Greater,
                (Some(_), None) => Ordering::Less,
                (Some(a), Some(b)) => a.cmp(b),
            }
        })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parse_version(text: &str) -> Option<Version> {
    let text = text.trim();
    let text = text.strip_prefix('v').or_else(|| text.strip_prefix('V')).unwrap_or(text);
    if text.is_empty() {
        return None;
    }
    let (core, suffix) = match text.find(['-', '+']) {
        Some(index) => (&text[..index], Some(&text[index..])),
        None => (text, None),
    };
    let prerelease = suffix
        .and_then(|suffix| suffix.strip_prefix('-'))
        .map(|pre| pre.split('+').next().unwrap_or(pre))
        .filter(|pre| !pre.is_empty())
        .map(str::to_owned);
    let mut parts = core.split('.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch = parts.next()?.parse().ok()?;
    if parts.next().is_some() {
        return None;
    }
    Some(Version { major, minor, patch, prerelease })
}

fn parse_tag_version(tag: &str) -> Option<Version> {
    parse_version(tag.strip_prefix('v')?)
}

fn parse_release_json(text: &str, current: &str, platform: Option<Platform>) -> Result<Option<Release>> {
    let value: Value = serde_json::from_str(text).map_err(|err| Error::Update(format!("bad release json: {err}")))?;
    let draft = value.get("draft").and_then(Value::as_bool).unwrap_or(false);
    let prerelease = value.get("prerelease").and_then(Value::as_bool).unwrap_or(false);
    if draft || prerelease {
        return Ok(None);
    }
    let tag =
        value.get("tag_name").and_then(Value::as_str).ok_or_else(|| Error::Update("release has no tag".into()))?;
    let remote = parse_tag_version(tag).ok_or_else(|| Error::Update(format!("bad release tag {tag:?}")))?;
    let current_parsed =
        parse_version(current).ok_or_else(|| Error::Update(format!("bad running version {current:?}")))?;
    if remote <= current_parsed {
        return Ok(None);
    }
    let platform = platform.ok_or_else(|| Error::Update("updates unsupported on this platform".into()))?;
    let assets = value.get("assets").and_then(Value::as_array);
    let asset_name = platform.asset_name();
    let asset_url = assets
        .and_then(|assets| select_asset(asset_name, assets))
        .ok_or_else(|| Error::Update(format!("release {tag}: no {asset_name} asset")))?;
    let checksums_url = assets.and_then(|assets| select_asset(SHA256SUMS, assets));
    let notes_url = value
        .get("html_url")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| format!("https://github.com/heditwo/ytm/releases/tag/{tag}"));
    Ok(Some(Release {
        version: remote.to_string(),
        tag: tag.to_owned(),
        notes_url,
        asset_name: asset_name.to_owned(),
        asset_url,
        checksums_url,
    }))
}

fn select_asset(asset_name: &str, assets: &[Value]) -> Option<String> {
    assets.iter().find_map(|asset| {
        let name = asset.get("name").and_then(Value::as_str)?;
        if name != asset_name {
            return None;
        }
        asset.get("browser_download_url").and_then(Value::as_str).map(str::to_owned)
    })
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(Error::Io)
}

async fn fetch_text(http: &reqwest::Client, url: &str) -> Result<String> {
    let response = http
        .get(url)
        .header(USER_AGENT, USER_AGENT_VALUE)
        .header(ACCEPT, "application/vnd.github+json")
        .send()
        .await?
        .error_for_status()?;
    Ok(response.text().await?)
}

async fn download_file(
    http: &reqwest::Client,
    url: &str,
    path: &Path,
    progress: &mut impl FnMut(u64, Option<u64>),
) -> Result<()> {
    let mut response = http.get(url).header(USER_AGENT, USER_AGENT_VALUE).send().await?.error_for_status()?;
    let total = response.content_length();
    let mut file = File::create(path)?;
    let mut downloaded = 0u64;
    progress(downloaded, total);
    while let Some(chunk) = response.chunk().await? {
        if chunk.is_empty() {
            continue;
        }
        file.write_all(&chunk)?;
        downloaded += chunk.len() as u64;
        progress(downloaded, total);
    }
    file.flush()?;
    Ok(())
}

fn temp_update_path(dir: &Path) -> PathBuf {
    let counter = TEMP_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
    dir.join(format!(".ytm-update-{}-{counter}.part", std::process::id()))
}

fn checksum_for(sums: &str, filename: &str) -> Option<String> {
    for line in sums.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(name) = parts.next() else { continue };
        let name = name.strip_prefix('*').unwrap_or(name);
        let name = name.strip_prefix("./").unwrap_or(name);
        if name != filename {
            continue;
        }
        if hash.len() != 64 || !hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return None;
        }
        return Some(hash.to_ascii_lowercase());
    }
    None
}

fn sha256_file(path: &Path) -> Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; PROGRESS_CHUNK];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(to_hex(&hasher.finalize()))
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn verify_sha256(path: &Path, expected_hex: &str) -> Result<()> {
    let actual = sha256_file(path)?;
    if actual.eq_ignore_ascii_case(expected_hex) {
        Ok(())
    } else {
        let name =
            path.file_name().map_or_else(|| path.display().to_string(), |name| name.to_string_lossy().into_owned());
        Err(Error::Update(format!("checksum mismatch for {name}: expected {expected_hex}, got {actual}")))
    }
}

#[allow(dead_code)]
fn has_cargo_target_dir(path: &Path) -> bool {
    let components: Vec<String> =
        path.components().map(|part| part.as_os_str().to_string_lossy().into_owned()).collect();
    let adjacent =
        components.windows(2).any(|pair| pair[0] == "target" && (pair[1] == "debug" || pair[1] == "release"));
    let triple = components.windows(3).any(|triple| {
        triple[0] == "target" && triple[1].contains('-') && (triple[2] == "debug" || triple[2] == "release")
    });
    adjacent || triple
}

#[allow(dead_code)]
fn linux_install_mode_for(exe: &Path, writable: bool) -> InstallMode {
    if !writable || exe.starts_with("/usr") || has_cargo_target_dir(exe) {
        InstallMode::NotifyOnly
    } else {
        InstallMode::InPlace
    }
}

#[allow(dead_code)]
fn windows_install_mode_for(writable: bool) -> InstallMode {
    if writable { InstallMode::InPlace } else { InstallMode::NotifyOnly }
}

#[cfg(unix)]
fn exe_writable(exe: &Path) -> bool {
    OpenOptions::new().write(true).open(exe).is_ok()
}

fn dir_writable(dir: &Path) -> bool {
    let counter = TEMP_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
    let probe = dir.join(format!(".ytm-write-test-{}-{counter}", std::process::id()));
    match OpenOptions::new().write(true).create_new(true).open(&probe) {
        Ok(file) => {
            drop(file);
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn install_archive(archive: &Path, exe: &Path) -> Result<()> {
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        install_linux_archive(archive, exe)
    }
    #[cfg(all(windows, target_arch = "x86_64"))]
    {
        let dir = exe.parent().ok_or_else(|| Error::Update(format!("no parent folder for {}", exe.display())))?;
        install_windows_zip_at(archive, dir)
    }
    #[cfg(not(any(all(target_os = "linux", target_arch = "x86_64"), all(windows, target_arch = "x86_64"))))]
    {
        let _ = (archive, exe);
        Err(Error::Update("self-update unsupported on this platform".into()))
    }
}

#[allow(dead_code)]
fn install_linux_archive(archive: &Path, target_exe: &Path) -> Result<()> {
    let parent =
        target_exe.parent().ok_or_else(|| Error::Update(format!("no parent folder for {}", target_exe.display())))?;
    let counter = TEMP_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
    let file_name = target_exe.file_name().and_then(|name| name.to_str()).unwrap_or("ytm");
    let temp = parent.join(format!(".{file_name}.new-{}-{counter}", std::process::id()));
    let result = (|| -> Result<()> {
        let file = File::open(archive)?;
        let decoder = flate2::read::GzDecoder::new(file);
        let mut tar = tar::Archive::new(decoder);
        let mut found = false;
        for entry in tar.entries()? {
            let mut entry = entry?;
            let path = entry.path()?;
            let Some(name) = path.file_name() else { continue };
            if name != "ytm" || !entry.header().entry_type().is_file() {
                continue;
            }
            let mut out = OpenOptions::new().write(true).create_new(true).open(&temp)?;
            std::io::copy(&mut entry, &mut out)?;
            out.flush()?;
            drop(out);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&temp, fs::Permissions::from_mode(0o755))?;
            }
            found = true;
            break;
        }
        if !found {
            return Err(Error::Update(format!("no ytm binary in {}", archive.display())));
        }
        fs::rename(&temp, target_exe)?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Replacement {
    name: String,
    backup: Option<String>,
}

fn sanitize_entry_name(name: &str) -> Option<String> {
    let name = name.trim();
    let name = name.strip_prefix("./").unwrap_or(name);
    if name.is_empty() || name == "." || name == ".." {
        return None;
    }
    if name.contains('/') || name.contains('\\') || name.contains(':') || name.contains('\0') {
        return None;
    }
    Some(name.to_owned())
}

fn plan_replacements(entry_names: &[String], existing: &[String]) -> Vec<Replacement> {
    entry_names
        .iter()
        .map(|name| Replacement {
            name: name.clone(),
            backup: existing.iter().any(|file| file == name).then(|| format!("{name}.old")),
        })
        .collect()
}

struct ZipEntry {
    index: usize,
    name: String,
}

#[allow(dead_code)]
fn install_windows_zip_at(archive: &Path, dir: &Path) -> Result<()> {
    let mut zip = zip::ZipArchive::new(File::open(archive)?).map_err(|err| Error::Update(format!("bad zip: {err}")))?;
    let mut entries = Vec::new();
    for index in 0..zip.len() {
        let file = zip.by_index(index).map_err(|err| Error::Update(format!("bad zip: {err}")))?;
        if file.is_dir() {
            continue;
        }
        let raw_name = file.name().map_err(|err| Error::Update(format!("bad zip entry name: {err}")))?;
        let name = sanitize_entry_name(&raw_name)
            .ok_or_else(|| Error::Update(format!("unexpected zip entry {raw_name:?}")))?;
        if entries.iter().any(|entry: &ZipEntry| entry.name == name) {
            return Err(Error::Update(format!("duplicate zip entry {name}")));
        }
        entries.push(ZipEntry { index, name });
    }
    if entries.is_empty() {
        return Err(Error::Update("empty zip archive".into()));
    }
    let existing: Vec<String> = match fs::read_dir(dir) {
        Ok(read) => read
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_file()))
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect(),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(err) => return Err(err.into()),
    };
    let names: Vec<String> = entries.iter().map(|entry| entry.name.clone()).collect();
    let plan = plan_replacements(&names, &existing);
    let mut renamed: Vec<(PathBuf, PathBuf)> = Vec::new();
    let mut temps: Vec<PathBuf> = Vec::new();
    let mut written: Vec<PathBuf> = Vec::new();
    let result = (|| -> Result<()> {
        for replacement in &plan {
            let Some(backup) = &replacement.backup else { continue };
            let dest = dir.join(&replacement.name);
            let old = dir.join(backup);
            if old.exists() {
                fs::remove_file(&old)?;
            }
            fs::rename(&dest, &old)?;
            renamed.push((dest, old));
        }
        for (position, entry) in entries.iter().enumerate() {
            let mut file = zip
                .by_index(entry.index)
                .map_err(|err| Error::Update(format!("read {} from zip: {err}", entry.name)))?;
            let tmp = dir.join(format!(".{}.new-{}-{position}", entry.name, std::process::id()));
            temps.push(tmp.clone());
            let mut out = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
            std::io::copy(&mut file, &mut out)
                .map_err(|err| Error::Update(format!("extract {}: {err}", entry.name)))?;
            out.flush()?;
            drop(out);
            let dest = dir.join(&entry.name);
            fs::rename(&tmp, &dest).map_err(|err| Error::Update(format!("install {}: {err}", entry.name)))?;
            temps.pop();
            written.push(dest);
        }
        Ok(())
    })();
    if let Err(err) = result {
        for tmp in temps {
            let _ = fs::remove_file(tmp);
        }
        for path in written {
            let _ = fs::remove_file(path);
        }
        for (dest, old) in renamed.into_iter().rev() {
            let _ = fs::remove_file(&dest);
            let _ = fs::rename(&old, &dest);
        }
        return Err(err);
    }
    Ok(())
}

fn cleanup_old_files_in(dir: &Path) -> Result<usize> {
    let mut removed = 0usize;
    let mut failure: Option<Error> = None;
    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        let Ok(kind) = entry.file_type() else { continue };
        if !kind.is_file() {
            continue;
        }
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if !name.to_ascii_lowercase().ends_with(".old") {
            continue;
        }
        match fs::remove_file(entry.path()) {
            Ok(()) => removed += 1,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => {
                if failure.is_none() {
                    failure = Some(Error::Update(format!("remove {}: {err}", entry.path().display())));
                }
            }
        }
    }
    match failure {
        Some(err) => Err(err),
        None => Ok(removed),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    use std::collections::HashMap;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    use std::ffi::OsString;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    use std::net::{SocketAddr, TcpListener, TcpStream};
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    use std::sync::{Arc, Mutex};
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    use std::thread;
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    use std::time::Duration;

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    static ENV_LOCK: Mutex<()> = Mutex::new(());

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock").as_nanos();
            let counter = TEMP_COUNTER.fetch_add(1, AtomicOrdering::Relaxed);
            let path = std::env::temp_dir().join(format!("ytm-update-{tag}-{}-{nanos}-{counter}", std::process::id()));
            fs::create_dir_all(&path).expect("create temp dir");
            Self(path)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn create_zip(path: &Path, files: &[(&str, &[u8])]) {
        let file = File::create(path).expect("create zip");
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, data) in files {
            zip.start_file(*name, options).expect("start zip entry");
            zip.write_all(data).expect("write zip entry");
        }
        zip.finish().expect("finish zip");
    }

    #[cfg(unix)]
    fn create_tar_gz(path: &Path, files: &[(&str, &[u8])]) {
        use std::io::Cursor;
        let file = File::create(path).expect("create tar.gz");
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        for (name, data) in files {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(tar::EntryType::Regular);
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_path(name).expect("tar path");
            header.set_cksum();
            builder.append(&header, Cursor::new(*data)).expect("append tar entry");
        }
        let encoder = builder.into_inner().expect("finish tar");
        encoder.finish().expect("finish gzip");
    }

    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read dir")
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn asset(name: &str, url: &str) -> Value {
        serde_json::json!({"name": name, "browser_download_url": url})
    }

    fn release_json(tag: &str, draft: bool, prerelease: bool, assets: Value) -> String {
        serde_json::json!({
            "tag_name": tag,
            "html_url": format!("https://github.com/heditwo/ytm/releases/tag/{tag}"),
            "draft": draft,
            "prerelease": prerelease,
            "assets": assets,
        })
        .to_string()
    }

    #[test]
    fn compares_versions_numerically() {
        assert_eq!(parse_version("v1.2.3").unwrap().to_string(), "1.2.3");
        assert_eq!(parse_version("0.10.0").unwrap().to_string(), "0.10.0");
        assert!(parse_version("1.2").is_none());
        assert!(parse_version("v1.2.3.4").is_none());
        assert!(parse_version("abc").is_none());
        assert!(parse_version("").is_none());
        assert!(parse_tag_version("v0.2.0").is_some());
        assert!(parse_tag_version("0.2.0").is_none());

        let newer = |a: &str, b: &str| parse_version(a).unwrap() > parse_version(b).unwrap();
        assert!(newer("0.2.0", "0.1.9"));
        assert!(newer("0.10.0", "0.9.9"));
        assert!(newer("1.0.0", "0.99.99"));
        assert!(!newer("0.1.0", "0.1.0"));
        assert!(!newer("0.1.0", "0.2.0"));
        assert!(newer("0.2.0", "0.2.0-rc1"));
        assert!(!newer("0.2.0-rc1", "0.2.0"));
        assert!(newer("0.2.0-rc2", "0.2.0-rc1"));
    }

    #[test]
    fn parses_release_and_selects_the_platform_asset() {
        let assets = serde_json::json!([
            asset("ytm-linux-x86_64.tar.gz", "https://example.test/linux.tar.gz"),
            asset("ytm-windows-x86_64.zip", "https://example.test/windows.zip"),
            asset("SHA256SUMS", "https://example.test/SHA256SUMS"),
        ]);
        let json = release_json("v0.2.0", false, false, assets);

        let linux = parse_release_json(&json, "0.1.0", Some(Platform::LinuxX86_64)).unwrap().expect("linux update");
        assert_eq!(linux.version, "0.2.0");
        assert_eq!(linux.tag, "v0.2.0");
        assert_eq!(linux.notes_url, "https://github.com/heditwo/ytm/releases/tag/v0.2.0");
        assert_eq!(linux.asset_name, "ytm-linux-x86_64.tar.gz");
        assert_eq!(linux.asset_url, "https://example.test/linux.tar.gz");
        assert_eq!(linux.checksums_url.as_deref(), Some("https://example.test/SHA256SUMS"));

        let windows =
            parse_release_json(&json, "0.1.0", Some(Platform::WindowsX86_64)).unwrap().expect("windows update");
        assert_eq!(windows.asset_name, "ytm-windows-x86_64.zip");
        assert_eq!(windows.asset_url, "https://example.test/windows.zip");
        assert_eq!(windows.checksums_url.as_deref(), Some("https://example.test/SHA256SUMS"));
    }

    #[test]
    fn skips_drafts_prereleases_and_non_newer_versions() {
        let assets = serde_json::json!([
            asset("ytm-linux-x86_64.tar.gz", "https://example.test/linux.tar.gz"),
            asset("SHA256SUMS", "https://example.test/SHA256SUMS"),
        ]);
        let linux = Some(Platform::LinuxX86_64);
        assert!(
            parse_release_json(&release_json("v0.2.0", true, false, assets.clone()), "0.1.0", linux).unwrap().is_none()
        );
        assert!(
            parse_release_json(&release_json("v0.2.0", false, true, assets.clone()), "0.1.0", linux).unwrap().is_none()
        );
        assert!(
            parse_release_json(&release_json("v0.1.0", false, false, assets.clone()), "0.1.0", linux)
                .unwrap()
                .is_none()
        );
        assert!(
            parse_release_json(&release_json("v0.0.9", false, false, assets.clone()), "0.1.0", linux)
                .unwrap()
                .is_none()
        );
        assert!(parse_release_json(&release_json("nightly", false, false, assets.clone()), "0.1.0", linux).is_err());

        let missing_asset = serde_json::json!([asset("SHA256SUMS", "https://example.test/SHA256SUMS")]);
        assert!(parse_release_json(&release_json("v0.2.0", false, false, missing_asset), "0.1.0", linux).is_err());

        let no_sums = serde_json::json!([asset("ytm-linux-x86_64.tar.gz", "https://example.test/linux.tar.gz")]);
        let release =
            parse_release_json(&release_json("v0.2.0", false, false, no_sums), "0.1.0", linux).unwrap().unwrap();
        assert!(release.checksums_url.is_none());
    }

    #[test]
    fn parses_sha256sums_formats() {
        let hash = "a".repeat(64);
        let sums = format!(
            "# generated by release\n{}  other.tar.gz\n{hash}  ytm-linux-x86_64.tar.gz\n{} *ytm-windows-x86_64.zip\n",
            "b".repeat(64),
            "C".repeat(64)
        );
        assert_eq!(checksum_for(&sums, "ytm-linux-x86_64.tar.gz"), Some(hash));
        assert_eq!(checksum_for(&sums, "ytm-windows-x86_64.zip"), Some("c".repeat(64)));
        assert_eq!(checksum_for(&sums, "missing.tar.gz"), None);
        assert_eq!(checksum_for("short  ytm-linux-x86_64.tar.gz", "ytm-linux-x86_64.tar.gz"), None);
        assert_eq!(checksum_for(&sums, "other.tar.gz"), Some("b".repeat(64)));
        let dotted = format!("{}  ./file.zip\n", "D".repeat(64));
        assert_eq!(checksum_for(&dotted, "file.zip"), Some("d".repeat(64)));
    }

    #[test]
    fn verifies_sha256_and_refuses_mismatch() {
        let dir = TempDir::new("sha");
        let file = dir.path().join("asset.bin");
        fs::write(&file, b"hello update").unwrap();
        let expected = sha256_file(&file).unwrap();
        assert_eq!(expected.len(), 64);
        verify_sha256(&file, &expected).unwrap();
        verify_sha256(&file, &expected.to_uppercase()).unwrap();
        let err = verify_sha256(&file, &"0".repeat(64)).unwrap_err().to_string();
        assert!(err.contains("checksum mismatch"), "{err}");
    }

    #[test]
    fn windows_replacement_plan_and_entry_names() {
        let names: Vec<String> =
            ["ytm.exe", "libmpv-2.dll", "README.txt"].iter().map(|name| (*name).to_owned()).collect();
        let existing: Vec<String> =
            ["ytm.exe", "libmpv-2.dll", "other.txt"].iter().map(|name| (*name).to_owned()).collect();
        let plan = plan_replacements(&names, &existing);
        assert_eq!(
            plan,
            vec![
                Replacement { name: "ytm.exe".into(), backup: Some("ytm.exe.old".into()) },
                Replacement { name: "libmpv-2.dll".into(), backup: Some("libmpv-2.dll.old".into()) },
                Replacement { name: "README.txt".into(), backup: None },
            ]
        );
        assert_eq!(sanitize_entry_name("./ytm.exe").as_deref(), Some("ytm.exe"));
        assert_eq!(sanitize_entry_name("qjs.exe").as_deref(), Some("qjs.exe"));
        for bad in ["", "..", "../ytm.exe", "dir/ytm.exe", "dir\\ytm.exe", "C:ytm.exe"] {
            assert!(sanitize_entry_name(bad).is_none(), "{bad:?} must be rejected");
        }
    }

    #[test]
    fn windows_install_replaces_files_and_cleanup_removes_old() {
        let target = TempDir::new("win-install");
        let archive_dir = TempDir::new("win-archive");
        fs::write(target.path().join("ytm.exe"), b"old-exe").unwrap();
        fs::write(target.path().join("libmpv-2.dll"), b"old-dll").unwrap();
        fs::write(target.path().join("keep.txt"), b"keep").unwrap();
        let archive = archive_dir.path().join("update.zip");
        create_zip(&archive, &[("./ytm.exe", b"new-exe"), ("libmpv-2.dll", b"new-dll"), ("README.txt", b"new-readme")]);

        install_windows_zip_at(&archive, target.path()).unwrap();

        assert_eq!(fs::read(target.path().join("ytm.exe")).unwrap(), b"new-exe");
        assert_eq!(fs::read(target.path().join("libmpv-2.dll")).unwrap(), b"new-dll");
        assert_eq!(fs::read(target.path().join("README.txt")).unwrap(), b"new-readme");
        assert_eq!(fs::read(target.path().join("ytm.exe.old")).unwrap(), b"old-exe");
        assert_eq!(fs::read(target.path().join("libmpv-2.dll.old")).unwrap(), b"old-dll");
        assert!(!target.path().join("README.txt.old").exists());
        assert_eq!(fs::read(target.path().join("keep.txt")).unwrap(), b"keep");

        assert_eq!(cleanup_old_files_in(target.path()).unwrap(), 2);
        assert!(!target.path().join("ytm.exe.old").exists());
        assert!(!target.path().join("libmpv-2.dll.old").exists());
        assert_eq!(fs::read(target.path().join("keep.txt")).unwrap(), b"keep");
        assert_eq!(cleanup_old_files_in(target.path()).unwrap(), 0);
    }

    #[test]
    fn windows_install_rolls_back_on_failure() {
        let target = TempDir::new("win-rollback");
        let archive_dir = TempDir::new("win-rollback-archive");
        fs::write(target.path().join("ytm.exe"), b"old-exe").unwrap();
        fs::write(target.path().join("libmpv-2.dll"), b"old-dll").unwrap();
        fs::create_dir(target.path().join("README.txt")).unwrap();
        let archive = archive_dir.path().join("update.zip");
        create_zip(&archive, &[("ytm.exe", b"new-exe"), ("libmpv-2.dll", b"new-dll"), ("README.txt", b"new-readme")]);

        let err = install_windows_zip_at(&archive, target.path()).unwrap_err();
        assert!(err.to_string().contains("README.txt"), "{err}");

        assert_eq!(fs::read(target.path().join("ytm.exe")).unwrap(), b"old-exe");
        assert_eq!(fs::read(target.path().join("libmpv-2.dll")).unwrap(), b"old-dll");
        assert!(target.path().join("README.txt").is_dir());
        assert!(!target.path().join("ytm.exe.old").exists());
        assert!(!target.path().join("libmpv-2.dll.old").exists());
        assert_eq!(file_names(target.path()), vec!["README.txt", "libmpv-2.dll", "ytm.exe"]);
    }

    #[test]
    fn invalid_zip_is_refused_without_touching_files() {
        let target = TempDir::new("win-invalid");
        let archive_dir = TempDir::new("win-invalid-archive");
        fs::write(target.path().join("ytm.exe"), b"old-exe").unwrap();
        let archive = archive_dir.path().join("broken.zip");
        fs::write(&archive, b"not a zip").unwrap();
        assert!(install_windows_zip_at(&archive, target.path()).is_err());
        assert_eq!(fs::read(target.path().join("ytm.exe")).unwrap(), b"old-exe");
        assert_eq!(file_names(target.path()), vec!["ytm.exe"]);
    }

    #[cfg(unix)]
    #[test]
    fn linux_install_replaces_binary_with_mode_0755() {
        use std::os::unix::fs::PermissionsExt;

        let target_dir = TempDir::new("linux-replace");
        let archive_dir = TempDir::new("linux-replace-archive");
        let target = target_dir.path().join("ytm");
        fs::write(&target, b"old-binary").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
        let archive = archive_dir.path().join("ytm-linux-x86_64.tar.gz");
        create_tar_gz(
            &archive,
            &[
                ("ytm-linux-x86_64/README.md", b"readme"),
                ("ytm-linux-x86_64/ytm", b"new-binary"),
                ("ytm-linux-x86_64/LICENSE", b"license"),
            ],
        );

        install_linux_archive(&archive, &target).unwrap();

        assert_eq!(fs::read(&target).unwrap(), b"new-binary");
        assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(file_names(target_dir.path()), vec!["ytm"]);
    }

    #[cfg(unix)]
    #[test]
    fn linux_install_rejects_archive_without_binary_and_keeps_old() {
        use std::os::unix::fs::PermissionsExt;

        let target_dir = TempDir::new("linux-reject");
        let archive_dir = TempDir::new("linux-reject-archive");
        let target = target_dir.path().join("ytm");
        fs::write(&target, b"old-binary").unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
        let archive = archive_dir.path().join("ytm-linux-x86_64.tar.gz");
        create_tar_gz(&archive, &[("ytm-linux-x86_64/README.md", b"readme")]);

        let err = install_linux_archive(&archive, &target).unwrap_err().to_string();
        assert!(err.contains("no ytm binary"), "{err}");
        assert_eq!(fs::read(&target).unwrap(), b"old-binary");
        assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
        assert_eq!(file_names(target_dir.path()), vec!["ytm"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn strips_deleted_suffix_from_replaced_exe_path() {
        let dir = TempDir::new("deleted");
        let exe = dir.path().join("ytm");
        fs::write(&exe, b"binary").unwrap();
        let deleted = PathBuf::from(format!("{} (deleted)", exe.display()));
        assert_eq!(strip_deleted_exe(&deleted), Some(exe));
        assert_eq!(strip_deleted_exe(dir.path()), None);
    }

    #[test]
    fn install_mode_refuses_read_only_usr_and_cargo_targets() {
        let user_bin = Path::new("/home/tester/.local/bin/ytm");
        assert_eq!(linux_install_mode_for(user_bin, true), InstallMode::InPlace);
        assert_eq!(linux_install_mode_for(user_bin, false), InstallMode::NotifyOnly);
        assert_eq!(linux_install_mode_for(Path::new("/usr/bin/ytm"), true), InstallMode::NotifyOnly);
        assert_eq!(linux_install_mode_for(Path::new("/usr/local/bin/ytm"), true), InstallMode::NotifyOnly);
        assert_eq!(
            linux_install_mode_for(Path::new("/home/tester/rune/target/debug/ytm"), true),
            InstallMode::NotifyOnly
        );
        assert_eq!(
            linux_install_mode_for(Path::new("/home/tester/rune/target/release/ytm"), true),
            InstallMode::NotifyOnly
        );
        assert_eq!(
            linux_install_mode_for(Path::new("/home/tester/rune/target/x86_64-unknown-linux-gnu/release/ytm"), true),
            InstallMode::NotifyOnly
        );
        assert_eq!(linux_install_mode_for(Path::new("/home/tester/release/ytm"), true), InstallMode::InPlace);
        assert_eq!(
            linux_install_mode_for(Path::new("/home/tester/Downloads/ytm-linux-x86_64/ytm"), true),
            InstallMode::InPlace
        );
        assert_eq!(windows_install_mode_for(true), InstallMode::InPlace);
        assert_eq!(windows_install_mode_for(false), InstallMode::NotifyOnly);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn test_binary_under_cargo_target_is_notify_only() {
        let exe = std::env::current_exe().unwrap();
        if has_cargo_target_dir(&exe) {
            assert_eq!(install_mode(), InstallMode::NotifyOnly);
        }
    }

    #[test]
    fn install_refuses_when_sha256sums_is_missing() {
        let release = Release {
            version: "0.2.0".into(),
            tag: "v0.2.0".into(),
            notes_url: "https://example.test/release".into(),
            asset_name: "ytm-linux-x86_64.tar.gz".into(),
            asset_url: "http://127.0.0.1:9/unused".into(),
            checksums_url: None,
        };
        let err = Updates::new().download_verified_archive(&release, |_, _| {}).unwrap_err().to_string();
        assert!(err.contains("no SHA256SUMS asset"), "{err}");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn install_refuses_in_notify_only_mode() {
        if install_mode() != InstallMode::NotifyOnly {
            return;
        }
        let release = Release {
            version: "0.2.0".into(),
            tag: "v0.2.0".into(),
            notes_url: "https://example.test/release".into(),
            asset_name: "ytm-linux-x86_64.tar.gz".into(),
            asset_url: "http://127.0.0.1:9/unused".into(),
            checksums_url: Some("http://127.0.0.1:9/SHA256SUMS".into()),
        };
        let err = Updates::new().download_and_install(&release, |_, _| {}).unwrap_err().to_string();
        assert!(err.contains("read-only install"), "{err}");
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    struct EnvGuard {
        saved: Vec<(&'static str, Option<OsString>)>,
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    impl EnvGuard {
        #[allow(unsafe_code)]
        fn set(pairs: &[(&'static str, &str)]) -> Self {
            let mut saved = Vec::new();
            for (key, value) in pairs {
                saved.push((*key, std::env::var_os(key)));
                unsafe {
                    std::env::set_var(key, value);
                }
            }
            Self { saved }
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    impl Drop for EnvGuard {
        #[allow(unsafe_code)]
        fn drop(&mut self) {
            for (key, value) in self.saved.drain(..) {
                unsafe {
                    match value {
                        Some(value) => std::env::set_var(key, value),
                        None => std::env::remove_var(key),
                    }
                }
            }
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    struct TestServer {
        addr: SocketAddr,
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    impl TestServer {
        fn start<F>(make_routes: F) -> Self
        where
            F: FnOnce(SocketAddr) -> HashMap<String, Vec<u8>> + Send + 'static,
        {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind test server");
            let addr = listener.local_addr().expect("test server addr");
            let routes = Arc::new(make_routes(addr));
            thread::spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { break };
                    let routes = Arc::clone(&routes);
                    thread::spawn(move || handle_connection(stream, &routes));
                }
            });
            Self { addr }
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn handle_connection(mut stream: TcpStream, routes: &HashMap<String, Vec<u8>>) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(10)));
        let mut request = Vec::new();
        let mut chunk = [0u8; 1024];
        loop {
            match stream.read(&mut chunk) {
                Ok(0) => return,
                Ok(read) => {
                    request.extend_from_slice(&chunk[..read]);
                    if request.windows(4).any(|window| window == b"\r\n\r\n") {
                        break;
                    }
                    if request.len() > 64 * 1024 {
                        return;
                    }
                }
                Err(_) => return,
            }
        }
        let text = String::from_utf8_lossy(&request);
        let path = text.lines().next().and_then(|line| line.split_whitespace().nth(1)).unwrap_or("/");
        if let Some(body) = routes.get(path) {
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\nContent-Type: application/octet-stream\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(body);
        } else {
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        }
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    fn e2e_routes(
        addr: SocketAddr,
        tag: &str,
        asset_name: &str,
        asset_bytes: Vec<u8>,
        sums: Vec<u8>,
    ) -> HashMap<String, Vec<u8>> {
        let base = format!("http://{addr}");
        let json = serde_json::json!({
            "tag_name": tag,
            "html_url": format!("https://github.com/heditwo/ytm/releases/tag/{tag}"),
            "draft": false,
            "prerelease": false,
            "assets": [
                {"name": asset_name, "browser_download_url": format!("{base}/assets/{asset_name}")},
                {"name": "SHA256SUMS", "browser_download_url": format!("{base}/assets/SHA256SUMS")},
            ],
        })
        .to_string()
        .into_bytes();
        HashMap::from([
            ("/releases/latest".to_owned(), json),
            (format!("/assets/{asset_name}"), asset_bytes),
            ("/assets/SHA256SUMS".to_owned(), sums),
        ])
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn end_to_end_check_download_verify_and_install_from_local_server() {
        use std::os::unix::fs::PermissionsExt;

        let _lock = ENV_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let work = TempDir::new("e2e");
        let archive = work.path().join("ytm-linux-x86_64.tar.gz");
        create_tar_gz(&archive, &[("ytm-linux-x86_64/ytm", b"new-e2e-binary")]);
        let archive_bytes = fs::read(&archive).unwrap();
        let expected_len = archive_bytes.len() as u64;
        let hash = sha256_file(&archive).unwrap();
        let sums = format!("{hash}  ytm-linux-x86_64.tar.gz\n").into_bytes();

        let server =
            TestServer::start(move |addr| e2e_routes(addr, "v99.0.0", "ytm-linux-x86_64.tar.gz", archive_bytes, sums));
        let base = format!("http://{}", server.addr);
        let xdg = TempDir::new("e2e-xdg");
        let data_home = xdg.path().join("data");
        let cache_home = xdg.path().join("cache");
        let update_url = format!("{base}/releases/latest");
        let _env = EnvGuard::set(&[
            ("YTM_UPDATE_URL", &update_url),
            ("XDG_DATA_HOME", data_home.to_str().unwrap()),
            ("XDG_CACHE_HOME", cache_home.to_str().unwrap()),
        ]);

        let updates = Updates::new();
        let release = updates.check().unwrap().expect("newer release");
        assert_eq!(release.version, "99.0.0");
        assert_eq!(release.tag, "v99.0.0");
        assert_eq!(release.notes_url, "https://github.com/heditwo/ytm/releases/tag/v99.0.0");
        assert_eq!(release.asset_name, "ytm-linux-x86_64.tar.gz");
        assert_eq!(release.asset_url, format!("{base}/assets/ytm-linux-x86_64.tar.gz"));
        assert_eq!(release.checksums_url.as_deref(), Some(format!("{base}/assets/SHA256SUMS").as_str()));

        let mut progress = Vec::new();
        let downloaded =
            updates.download_verified_archive(&release, |done, total| progress.push((done, total))).unwrap();
        assert!(progress.len() >= 2, "progress callbacks: {progress:?}");
        assert_eq!(progress.last().copied(), Some((expected_len, Some(expected_len))));
        assert!(downloaded.starts_with(cache_home.join("ytm").join("updates")));

        let bin_dir = xdg.path().join("bin");
        fs::create_dir_all(&bin_dir).unwrap();
        let target = bin_dir.join("ytm");
        fs::write(&target, b"old-binary").unwrap();
        install_archive(&downloaded, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new-e2e-binary");
        assert_eq!(fs::metadata(&target).unwrap().permissions().mode() & 0o777, 0o755);
        fs::remove_file(&downloaded).unwrap();
        assert!(file_names(&cache_home.join("ytm").join("updates")).is_empty());
    }

    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    #[test]
    fn end_to_end_refuses_checksum_mismatch_and_removes_temp_archive() {
        let _lock = ENV_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        let asset_bytes = b"asset bytes that do not match the checksum".to_vec();
        let sums = format!("{}  ytm-linux-x86_64.tar.gz\n", "0".repeat(64)).into_bytes();
        let server =
            TestServer::start(move |addr| e2e_routes(addr, "v99.0.1", "ytm-linux-x86_64.tar.gz", asset_bytes, sums));
        let base = format!("http://{}", server.addr);
        let xdg = TempDir::new("e2e-mismatch-xdg");
        let data_home = xdg.path().join("data");
        let cache_home = xdg.path().join("cache");
        let update_url = format!("{base}/releases/latest");
        let _env = EnvGuard::set(&[
            ("YTM_UPDATE_URL", &update_url),
            ("XDG_DATA_HOME", data_home.to_str().unwrap()),
            ("XDG_CACHE_HOME", cache_home.to_str().unwrap()),
        ]);

        let updates = Updates::new();
        let release = updates.check().unwrap().expect("newer release");
        let err = updates.download_verified_archive(&release, |_, _| {}).unwrap_err().to_string();
        assert!(err.contains("checksum mismatch"), "{err}");
        assert!(file_names(&cache_home.join("ytm").join("updates")).is_empty());
    }
}
