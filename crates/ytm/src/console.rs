//! Attaches to the parent terminal for CLI output in GUI-subsystem Windows builds.

#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn attach_to_parent() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: AttachConsole has no memory-safety preconditions; failure is harmless.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
pub(crate) fn attach_to_parent() {}
