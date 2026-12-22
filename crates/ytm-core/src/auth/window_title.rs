//! The sign-in window's title, as a sign that the sign-in finished.
//!
//! On Windows, Chrome and Edge lock their History database while they run, so ytm cannot see
//! the visit to music.youtube.com there. An `--app` window's title is its page's title, though:
//! "Sign in - Google Accounts" during sign-in, "YouTube Music" after it.

/// Whether a visible top-level window of process `pid` shows YouTube Music.
#[cfg(windows)]
#[allow(unsafe_code)]
pub(super) fn shows_youtube_music(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{HWND, LPARAM};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
    };

    struct Search {
        pid: u32,
        found: bool,
    }

    unsafe extern "system" fn visit(hwnd: HWND, lparam: LPARAM) -> i32 {
        // SAFETY: lparam is the `Search` that `shows_youtube_music` passed to EnumWindows, which
        // outlives the enumeration and is only used on this thread.
        let search = unsafe { &mut *(lparam as *mut Search) };
        let mut owner = 0;
        // SAFETY: hwnd comes from EnumWindows; the out-pointer and buffer are valid for the call.
        let title = unsafe {
            GetWindowThreadProcessId(hwnd, &mut owner);
            if owner != search.pid || IsWindowVisible(hwnd) == 0 {
                return 1;
            }
            let mut buffer = [0u16; 256];
            let len = GetWindowTextW(hwnd, buffer.as_mut_ptr(), buffer.len() as i32);
            String::from_utf16_lossy(&buffer[..len.max(0) as usize])
        };
        if is_youtube_music_title(&title) {
            search.found = true;
            return 0;
        }
        1
    }

    let mut search = Search { pid, found: false };
    // SAFETY: `visit` matches WNDENUMPROC and only dereferences `search` during this call.
    unsafe { EnumWindows(Some(visit), &mut search as *mut Search as LPARAM) };
    search.found
}

/// Linux reads the visit from History instead, which the browser does not lock there.
#[cfg(not(windows))]
pub(super) fn shows_youtube_music(_pid: u32) -> bool {
    false
}

#[cfg_attr(not(windows), allow(dead_code))]
fn is_youtube_music_title(title: &str) -> bool {
    title.starts_with("YouTube Music")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognises_the_youtube_music_title_only() {
        assert!(is_youtube_music_title("YouTube Music"));
        assert!(is_youtube_music_title("YouTube Music - Microsoft Edge"));
        assert!(!is_youtube_music_title("Sign in - Google Accounts"));
        assert!(!is_youtube_music_title("2-Step Verification"));
        assert!(!is_youtube_music_title(""));
    }
}
