//! Windows release builds use the GUI subsystem, so starting ytm from Start or Explorer opens no
//! console window. Subcommands such as `ytm login` still need to print to the terminal they ran
//! from, so they attach to it.

#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn attach_to_parent() {
    use windows_sys::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    // SAFETY: AttachConsole takes a process ID and has no memory-safety preconditions. It fails
    // harmlessly when the parent has no console, and then output goes nowhere, as before.
    unsafe {
        AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
pub(crate) fn attach_to_parent() {}
