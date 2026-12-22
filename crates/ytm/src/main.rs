//! ytm: a native YouTube Music client.
//!
//! `app` owns the state and everything that changes it; `ui` turns that state into Rune
//! elements and never mutates it outside event handlers. Network and disk work lives in
//! `ytm-core` and runs on Rune's task pool.

#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod app;
mod cli;
mod console;
mod install;
mod ui;

use rune::{App, AppSpec};

use crate::app::State;

const TITLE: &str = "YouTube Music";
/// Wayland `app_id` and X11 `WM_CLASS`; the Linux desktop entry has the same name, which is how
/// launchers and taskbars find the icon.
const APP_ID: &str = "io.github.heditwo.ytm";
const WINDOW_SIZE: (f32, f32) = (1120.0, 740.0);

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !args.is_empty() {
        console::attach_to_parent();
    }
    set_identity();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    let spec = AppSpec {
        setup: Some(app::setup),
        poll: Some(app::poll),
        on_key: Some(app::on_key),
        scenes: app::SCENES,
        // `App::init` below builds the state, because it needs the app handle.
        ..AppSpec::new(TITLE, WINDOW_SIZE, || unreachable!(), ui::view)
    };
    let app = App::new(spec).titlebar(rune::Titlebar::new(ui::TITLEBAR_HEIGHT));
    let handle = app.handle();
    let ready = handle.clone();
    app.init(move || State::new(handle)).on_ready(move |_| ready.update(|s, _| s.start())).run();
}

/// Tells the OS which app this is and what its icon looks like, before any window opens.
fn set_identity() {
    #[cfg(windows)]
    set_app_user_model_id();
    rune::set_app_id(APP_ID);
    // The icon resource that build.rs puts into ytm.exe.
    #[cfg(windows)]
    rune::set_app_icon_resource(1);
    // For compositors that take a window icon; others use the desktop entry's icon.
    #[cfg(target_os = "linux")]
    if let Err(err) = rune::set_app_icon(include_bytes!("../../../assets/icon/ytm-256.png").as_slice()) {
        eprintln!("ytm: could not set the window icon: {err}");
    }
}

/// Windows ties the taskbar and media flyout to this ID. The Start menu shortcut that
/// `ytm install` makes carries the same value in its `AppUserModelID` property.
#[cfg(windows)]
#[allow(unsafe_code)]
fn set_app_user_model_id() {
    use windows_sys::Win32::UI::Shell::SetCurrentProcessExplicitAppUserModelID;
    let id: Vec<u16> = APP_ID.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: `id` is a null-terminated wide string that outlives the call.
    let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(id.as_ptr()) };
    if hr < 0 {
        eprintln!("ytm: could not set the AppUserModelID: 0x{hr:08X}");
    }
}
