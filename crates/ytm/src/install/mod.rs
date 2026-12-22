//! Install and uninstall commands.

mod plan;

#[cfg(unix)]
mod linux;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub(crate) fn install(args: &[String]) -> Result<String, String> {
    linux::install(args)
}

#[cfg(unix)]
pub(crate) fn uninstall(args: &[String]) -> Result<String, String> {
    linux::uninstall(args)
}

#[cfg(windows)]
pub(crate) fn install(args: &[String]) -> Result<String, String> {
    windows::install(args)
}

#[cfg(windows)]
pub(crate) fn uninstall(args: &[String]) -> Result<String, String> {
    windows::uninstall(args)
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn install(args: &[String]) -> Result<String, String> {
    let _ = args;
    Err("Couldn't install: not supported on this platform".into())
}

#[cfg(not(any(unix, windows)))]
pub(crate) fn uninstall(args: &[String]) -> Result<String, String> {
    let _ = args;
    Err("Couldn't uninstall: not supported on this platform".into())
}
