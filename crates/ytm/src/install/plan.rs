//! Path planning for `ytm install` and `ytm uninstall`, kept free of OS calls so it can be tested
//! on every platform.

use std::path::{Path, PathBuf};

pub(crate) const APP_ID: &str = "io.github.heditwo.ytm";
pub(crate) const DISPLAY_NAME: &str = "YouTube Music";
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const PUBLISHER: &str = "heditwo";
pub(crate) const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Files the Windows zip holds and the installer copies next to the installed executable.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) const RUNTIME_FILES: [&str; 4] = ["ytm.exe", "libmpv-2.dll", "yt-dlp.exe", "qjs.exe"];

/// `HKCU` subkey for the Programs and Features entry.
pub(crate) const WINDOWS_UNINSTALL_KEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Uninstall\io.github.heditwo.ytm";

#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) struct LinuxPaths {
    pub(crate) bin: PathBuf,
    pub(crate) desktop: PathBuf,
    pub(crate) icon_svg: PathBuf,
    pub(crate) icon_png: PathBuf,
    pub(crate) data_dir: PathBuf,
    pub(crate) cache_dir: PathBuf,
}

#[cfg_attr(not(unix), allow(dead_code))]
impl LinuxPaths {
    pub(crate) fn new(home: &Path, data_home: Option<&Path>, cache_home: Option<&Path>) -> Self {
        let data = data_home.map(Path::to_path_buf).unwrap_or_else(|| home.join(".local").join("share"));
        let cache = cache_home.map(Path::to_path_buf).unwrap_or_else(|| home.join(".cache"));
        Self {
            bin: home.join(".local").join("bin").join("ytm"),
            desktop: data.join("applications").join(format!("{APP_ID}.desktop")),
            icon_svg: data.join("icons").join("hicolor").join("scalable").join("apps").join(format!("{APP_ID}.svg")),
            icon_png: data.join("icons").join("hicolor").join("256x256").join("apps").join(format!("{APP_ID}.png")),
            data_dir: data.join("ytm"),
            cache_dir: cache.join("ytm"),
        }
    }

    pub(crate) fn from_env() -> Result<Self, String> {
        let home = env_path("HOME")?;
        let data = env_optional_path("XDG_DATA_HOME");
        let cache = env_optional_path("XDG_CACHE_HOME");
        Ok(Self::new(&home, data.as_deref(), cache.as_deref()))
    }
}

#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) struct WindowsPaths {
    pub(crate) install_dir: PathBuf,
    pub(crate) exe: PathBuf,
    pub(crate) shortcut: PathBuf,
    pub(crate) data_dir: PathBuf,
    pub(crate) registry_key: String,
    pub(crate) version: String,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl WindowsPaths {
    pub(crate) fn new(local_appdata: &Path, appdata: &Path, version: &str) -> Self {
        let install_dir = local_appdata.join("Programs").join("ytm");
        let exe = install_dir.join("ytm.exe");
        Self {
            shortcut: appdata
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs")
                .join(format!("{DISPLAY_NAME}.lnk")),
            data_dir: local_appdata.join("ytm"),
            install_dir,
            exe,
            registry_key: WINDOWS_UNINSTALL_KEY.to_owned(),
            version: version.to_owned(),
        }
    }

    pub(crate) fn from_env() -> Result<Self, String> {
        let local = env_path("LOCALAPPDATA")?;
        let roaming = env_path("APPDATA")?;
        Ok(Self::new(&local, &roaming, VERSION))
    }

    /// The value written to `UninstallString`: the installed executable with its subcommand.
    pub(crate) fn uninstall_string(&self) -> String {
        format!("\"{}\" uninstall", self.exe.display())
    }

    /// The value written to `DisplayIcon`: the executable's icon resource, index 0.
    pub(crate) fn display_icon(&self) -> String {
        format!("\"{}\",0", self.exe.display())
    }
}

/// Command line for `cmd.exe /C` that removes `dir` after uninstall exits.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn delayed_rmdir_command(dir: &Path) -> String {
    format!("ping -n 3 127.0.0.1 >NUL & rmdir /S /Q \"{}\"", dir.display())
}

fn env_path(name: &str) -> Result<PathBuf, String> {
    env_optional_path(name).ok_or_else(|| format!("{name} is not set"))
}

fn env_optional_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_paths_follow_xdg_defaults() {
        let home = Path::new("/home/tester");
        let paths = LinuxPaths::new(home, None, None);
        assert_eq!(paths.bin, Path::new("/home/tester/.local/bin/ytm"));
        assert_eq!(paths.desktop, Path::new("/home/tester/.local/share/applications/io.github.heditwo.ytm.desktop"));
        assert_eq!(
            paths.icon_svg,
            Path::new("/home/tester/.local/share/icons/hicolor/scalable/apps/io.github.heditwo.ytm.svg")
        );
        assert_eq!(
            paths.icon_png,
            Path::new("/home/tester/.local/share/icons/hicolor/256x256/apps/io.github.heditwo.ytm.png")
        );
        assert_eq!(paths.data_dir, Path::new("/home/tester/.local/share/ytm"));
        assert_eq!(paths.cache_dir, Path::new("/home/tester/.cache/ytm"));
    }

    #[test]
    fn linux_paths_use_xdg_data_and_cache_home() {
        let home = Path::new("/home/tester");
        let data = Path::new("/data/xdg");
        let cache = Path::new("/cache/xdg");
        let paths = LinuxPaths::new(home, Some(data), Some(cache));
        assert_eq!(paths.bin, Path::new("/home/tester/.local/bin/ytm"));
        assert_eq!(paths.desktop, Path::new("/data/xdg/applications/io.github.heditwo.ytm.desktop"));
        assert_eq!(paths.icon_png, Path::new("/data/xdg/icons/hicolor/256x256/apps/io.github.heditwo.ytm.png"));
        assert_eq!(paths.data_dir, Path::new("/data/xdg/ytm"));
        assert_eq!(paths.cache_dir, Path::new("/cache/xdg/ytm"));
    }

    #[test]
    fn windows_paths_place_install_files_under_localappdata() {
        let local = Path::new(r"C:\Users\tester\AppData\Local");
        let roaming = Path::new(r"C:\Users\tester\AppData\Roaming");
        let paths = WindowsPaths::new(local, roaming, "1.2.3");

        let install_dir = local.join("Programs").join("ytm");
        assert_eq!(paths.install_dir, install_dir);
        assert_eq!(paths.exe, install_dir.join("ytm.exe"));
        assert_eq!(paths.data_dir, local.join("ytm"));
        assert_eq!(
            paths.shortcut,
            roaming.join("Microsoft").join("Windows").join("Start Menu").join("Programs").join("YouTube Music.lnk")
        );
        assert_eq!(paths.registry_key, WINDOWS_UNINSTALL_KEY);
        assert_eq!(paths.registry_key, r"Software\Microsoft\Windows\CurrentVersion\Uninstall\io.github.heditwo.ytm");
        assert_eq!(paths.version, "1.2.3");
    }

    #[test]
    fn windows_delayed_rmdir_command_quotes_the_folder() {
        let dir = Path::new(r"C:\Users\test user\AppData\Local\Programs\ytm");
        assert_eq!(
            delayed_rmdir_command(dir),
            r#"ping -n 3 127.0.0.1 >NUL & rmdir /S /Q "C:\Users\test user\AppData\Local\Programs\ytm""#
        );
    }

    #[test]
    fn windows_paths_build_shell_and_registry_strings() {
        let local = Path::new(r"C:\Users\tester\AppData\Local");
        let roaming = Path::new(r"C:\Users\tester\AppData\Roaming");
        let paths = WindowsPaths::new(local, roaming, VERSION);
        let exe = paths.exe.display();
        assert_eq!(paths.uninstall_string(), format!("\"{exe}\" uninstall"));
        assert_eq!(paths.display_icon(), format!("\"{exe}\",0"));
        assert_eq!(RUNTIME_FILES, ["ytm.exe", "libmpv-2.dll", "yt-dlp.exe", "qjs.exe"]);
        assert_eq!(APP_ID, "io.github.heditwo.ytm");
    }
}
