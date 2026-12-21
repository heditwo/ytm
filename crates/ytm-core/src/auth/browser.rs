//! Finding a Chromium-family browser for the sign-in window. Firefox does not speak the Chrome
//! DevTools protocol that the window depends on.

use std::path::PathBuf;

/// Executable names to look for on `PATH`, most likely first.
#[cfg(not(windows))]
const ON_PATH: &[&str] = &[
    "chromium",
    "google-chrome-stable",
    "google-chrome",
    "brave",
    "brave-browser",
    "microsoft-edge-stable",
    "vivaldi-stable",
];

#[cfg(windows)]
const ON_PATH: &[&str] = &["chrome.exe", "msedge.exe", "brave.exe"];

/// Windows browsers install outside `PATH`: per machine under Program Files, or per user under
/// Local AppData. Edge ships with Windows, so the last entry is always there.
#[cfg(windows)]
const INSTALL_DIRS: &[(&str, &str)] = &[
    ("ProgramFiles", r"Google\Chrome\Application\chrome.exe"),
    ("ProgramFiles(x86)", r"Google\Chrome\Application\chrome.exe"),
    ("LOCALAPPDATA", r"Google\Chrome\Application\chrome.exe"),
    ("ProgramFiles", r"BraveSoftware\Brave-Browser\Application\brave.exe"),
    ("LOCALAPPDATA", r"BraveSoftware\Brave-Browser\Application\brave.exe"),
    ("ProgramFiles(x86)", r"Microsoft\Edge\Application\msedge.exe"),
    ("ProgramFiles", r"Microsoft\Edge\Application\msedge.exe"),
];

/// Names shown when no browser is found.
pub(super) const KNOWN: &str = "Chromium, Google Chrome, Brave, Microsoft Edge or Vivaldi";

pub(super) fn find() -> Option<PathBuf> {
    on_path().or_else(installed)
}

fn on_path() -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    ON_PATH.iter().find_map(|name| std::env::split_paths(&paths).map(|dir| dir.join(name)).find(|p| p.is_file()))
}

#[cfg(windows)]
fn installed() -> Option<PathBuf> {
    INSTALL_DIRS.iter().find_map(|(root, relative)| {
        let path = PathBuf::from(std::env::var_os(root)?).join(relative);
        path.is_file().then_some(path)
    })
}

#[cfg(not(windows))]
fn installed() -> Option<PathBuf> {
    None
}
