//! A native YouTube Music client: `app` owns state, `ui` renders it.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod cli;
mod console;
mod install;
mod log;
mod ui;

use rune::{App, AppSpec};

use crate::app::State;

const TITLE: &str = "YouTube Music";
/// Wayland `app_id` and X11 `WM_CLASS`, matching the desktop entry.
const APP_ID: &str = "io.github.heditwo.ytm";
const WINDOW_SIZE: (f32, f32) = (1120.0, 740.0);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        console::attach_to_parent();
    }
    log::init();
    set_identity();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    let spec = AppSpec {
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(app::on_key),
        scenes: app::SCENES,
        // `App::init` builds the state because it needs the app handle.
        ..AppSpec::new(TITLE, WINDOW_SIZE, || unreachable!(), ui::view)
    };
    let app = App::new(spec).titlebar(rune::Titlebar::new(ui::TITLEBAR_HEIGHT));
    let handle = app.handle();
    let ready = handle.clone();
    app.init(move || State::new(handle)).on_ready(move |_| ready.update(|s, _| s.start())).run();
}

/// Sets the app ID and icon before any window opens.
fn set_identity() {
    #[cfg(windows)]
    set_app_user_model_id();
    rune::set_app_id(APP_ID);
    // Icon resource from build.rs.
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    // Fallback for compositors without a desktop entry icon.
    #[cfg(target_os = "linux")]
    if let Err(err) = rune::set_app_icon(include_bytes!("../../../assets/icon/ytm-256.png").as_slice()) {
        eprintln!("ytm: couldn't set the window icon: {err}");
    }
}

/// Windows taskbar identity; matches the Start menu shortcut.
#[cfg(windows)]
#[allow(unsafe_code)]
fn set_app_user_model_id() {
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    let id: Vec<u16> = APP_ID.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `id` is a null-terminated wide string that outlives the call.
    let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(id.as_ptr()) };
    if hr < 0 {
        eprintln!("ytm: couldn't set the app ID: 0x{hr:08X}");
    }
}
