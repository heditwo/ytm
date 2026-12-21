use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;

/// A command for a helper program such as yt-dlp. A copy next to ytm's own executable wins over
/// one on `PATH`, so a packaged build needs nothing installed. On Windows the helper gets no
/// console window, which would otherwise flash up from a GUI app.
pub(crate) fn helper(name: &str) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(bundled(name).map_or_else(|| OsString::from(name), PathBuf::into_os_string));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// The helper `name` in the folder of ytm's executable, if it ships there.
pub(crate) fn bundled(name: &str) -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let path = exe.parent()?.join(format!("{name}{}", std::env::consts::EXE_SUFFIX));
    path.is_file().then_some(path)
}
