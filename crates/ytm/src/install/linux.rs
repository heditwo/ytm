//! Linux install and uninstall: copy the executable, desktop entry and icons into the user's
//! `XDG` folders.

use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::{Command, Stdio};

use super::plan::LinuxPaths;

const DESKTOP_ENTRY: &str = include_str!("../../../../packaging/linux/io.github.heditwo.ytm.desktop");
const ICON_SVG: &[u8] = include_bytes!("../../../../assets/icon/ytm.svg");
const ICON_PNG: &[u8] = include_bytes!("../../../../assets/icon/ytm-256.png");

const INSTALL_USAGE: &str = "usage: ytm install";
const UNINSTALL_USAGE: &str = "usage: ytm uninstall [--purge]";

pub(crate) fn install(args: &[String]) -> Result<String, String> {
    if let Some(extra) = args.first() {
        return Err(format!("{INSTALL_USAGE} (unexpected argument \"{extra}\")"));
    }
    let paths = LinuxPaths::from_env()?;
    let exe = std::env::current_exe().map_err(|err| format!("cannot find the ytm executable: {err}"))?;
    install_at(&paths, &exe)?;
    Ok("Installed ytm. Make sure ~/.local/bin is on PATH.".into())
}

pub(crate) fn uninstall(args: &[String]) -> Result<String, String> {
    let mut purge = false;
    for arg in args {
        match arg.as_str() {
            "--purge" => purge = true,
            other => return Err(format!("{UNINSTALL_USAGE} (unexpected argument \"{other}\")")),
        }
    }
    let paths = LinuxPaths::from_env()?;
    uninstall_at(&paths, purge)?;
    Ok(if purge {
        "Uninstalled ytm and removed your data.".into()
    } else {
        "Uninstalled ytm. Your data is kept.".into()
    })
}

fn install_at(paths: &LinuxPaths, exe: &Path) -> Result<(), String> {
    install_exe(exe, &paths.bin)?;
    write_file(&paths.desktop, DESKTOP_ENTRY.as_bytes())?;
    write_file(&paths.icon_svg, ICON_SVG)?;
    write_file(&paths.icon_png, ICON_PNG)?;
    refresh_caches(paths);
    Ok(())
}

fn uninstall_at(paths: &LinuxPaths, purge: bool) -> Result<(), String> {
    for file in [&paths.bin, &paths.desktop, &paths.icon_svg, &paths.icon_png] {
        remove_file_if_exists(file)?;
    }
    if purge {
        remove_dir_if_exists(&paths.data_dir)?;
        remove_dir_if_exists(&paths.cache_dir)?;
    }
    refresh_caches(paths);
    Ok(())
}

fn install_exe(exe: &Path, dest: &Path) -> Result<(), String> {
    if same_file(exe, dest) {
        return Ok(());
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    fs::copy(exe, dest).map_err(|err| format!("cannot copy {} to {}: {err}", exe.display(), dest.display()))?;
    fs::set_permissions(dest, fs::Permissions::from_mode(0o755))
        .map_err(|err| format!("cannot make {} executable: {err}", dest.display()))?;
    Ok(())
}

fn write_file(path: &Path, contents: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|err| format!("cannot create {}: {err}", parent.display()))?;
    }
    fs::write(path, contents).map_err(|err| format!("cannot write {}: {err}", path.display()))
}

fn remove_file_if_exists(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("cannot remove {}: {err}", path.display())),
    }
}

fn remove_dir_if_exists(path: &Path) -> Result<(), String> {
    match fs::remove_dir_all(path) {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(format!("cannot remove {}: {err}", path.display())),
    }
}

fn same_file(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => a == b,
    }
}

fn refresh_caches(paths: &LinuxPaths) {
    if let Some(apps) = paths.desktop.parent() {
        run_quiet("update-desktop-database", &["-q"], apps);
    }
    if let Some(hicolor) = paths.icon_svg.ancestors().nth(3).filter(|dir| dir.is_dir()) {
        run_quiet("gtk-update-icon-cache", &["-q", "-t"], hicolor);
    }
}

fn run_quiet(program: &str, args: &[&str], dir: &Path) {
    let _ = Command::new(program)
        .args(args)
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now().duration_since(UNIX_EPOCH).expect("clock before epoch").as_nanos();
            let path = std::env::temp_dir().join(format!("ytm-{tag}-{}-{nanos}", std::process::id()));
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

    fn fake_exe(dir: &Path) -> PathBuf {
        let exe = dir.join("ytm-binary");
        fs::write(&exe, b"fake ytm executable").expect("write fake executable");
        exe
    }

    #[test]
    fn install_then_uninstall_round_trip() {
        let home = TempDir::new("home");
        let source = TempDir::new("source");
        let exe = fake_exe(source.path());
        let paths = LinuxPaths::new(home.path(), None, None);

        install_at(&paths, &exe).expect("install");

        assert_eq!(fs::read(&paths.bin).expect("read installed binary"), b"fake ytm executable");
        let mode = fs::metadata(&paths.bin).expect("binary metadata").permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
        assert_eq!(fs::read_to_string(&paths.desktop).expect("read desktop entry"), DESKTOP_ENTRY);
        assert_eq!(fs::read(&paths.icon_svg).expect("read svg"), ICON_SVG);
        assert_eq!(fs::read(&paths.icon_png).expect("read png"), ICON_PNG);

        fs::create_dir_all(paths.data_dir.join("sign-in-browser")).expect("create user data");
        fs::write(paths.data_dir.join("library.db"), b"data").expect("write user data");
        fs::create_dir_all(&paths.cache_dir).expect("create cache");
        fs::write(paths.cache_dir.join("thumbs"), b"cache").expect("write cache");

        uninstall_at(&paths, false).expect("uninstall");
        for file in [&paths.bin, &paths.desktop, &paths.icon_svg, &paths.icon_png] {
            assert!(!file.exists(), "{} should be removed", file.display());
        }
        assert!(paths.data_dir.join("library.db").exists());
        assert!(paths.cache_dir.join("thumbs").exists());
    }

    #[test]
    fn uninstall_purge_removes_user_data_and_cache() {
        let home = TempDir::new("home-purge");
        let source = TempDir::new("source-purge");
        let exe = fake_exe(source.path());
        let paths = LinuxPaths::new(home.path(), None, None);

        install_at(&paths, &exe).expect("install");
        fs::create_dir_all(&paths.data_dir).expect("create data dir");
        fs::write(paths.data_dir.join("cookies.txt"), b"secret").expect("write data");
        fs::create_dir_all(&paths.cache_dir).expect("create cache dir");
        fs::write(paths.cache_dir.join("players"), b"cache").expect("write cache");

        uninstall_at(&paths, true).expect("uninstall --purge");
        for file in [&paths.bin, &paths.desktop, &paths.icon_svg, &paths.icon_png] {
            assert!(!file.exists(), "{} should be removed", file.display());
        }
        assert!(!paths.data_dir.exists());
        assert!(!paths.cache_dir.exists());
    }

    #[test]
    fn uninstall_when_not_installed_succeeds() {
        let home = TempDir::new("home-none");
        let paths = LinuxPaths::new(home.path(), None, None);
        uninstall_at(&paths, false).expect("uninstall is idempotent");
    }

    #[test]
    fn reinstall_from_installed_location_keeps_files() {
        let home = TempDir::new("home-reinstall");
        let source = TempDir::new("source-reinstall");
        let exe = fake_exe(source.path());
        let paths = LinuxPaths::new(home.path(), None, None);

        install_at(&paths, &exe).expect("install");
        install_at(&paths, &paths.bin).expect("reinstall skips copying the running binary");
        assert_eq!(fs::read(&paths.bin).expect("read installed binary"), b"fake ytm executable");
        assert!(paths.desktop.exists());
    }

    #[test]
    fn rejects_unknown_arguments() {
        assert!(install(&["extra".into()]).is_err());
        assert!(uninstall(&["--force".into()]).is_err());
    }
}
