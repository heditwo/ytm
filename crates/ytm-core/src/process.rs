use std::path::{Path, PathBuf};
use std::process::Command;

/// A command for the helper program `name`, such as yt-dlp, found by [`find`].
pub(crate) fn helper(name: &str) -> Command {
    match find(name) {
        Some(path) => helper_at(&path),
        None => helper_at(Path::new(name)),
    }
}

/// A command for a helper at a known path. On Windows it gets no console window, which would
/// otherwise flash up from a GUI app.
pub(crate) fn helper_at(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// A helper next to ytm's executable wins over one on `PATH`, so a packaged build needs nothing
/// installed.
pub(crate) fn find(name: &str) -> Option<PathBuf> {
    bundled(name).or_else(|| on_path(name))
}

/// The helper `name` in the folder of ytm's executable.
pub(crate) fn bundled(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join(executable(name));
    path.is_file().then_some(path)
}

fn on_path(name: &str) -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    std::env::split_paths(&paths).map(|dir| dir.join(executable(name))).find(|path| path.is_file())
}

fn executable(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}
