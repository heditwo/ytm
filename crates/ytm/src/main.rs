//! ytm: a native YouTube Music client.
//!
//! `app` owns the state and everything that changes it; `ui` turns that state into Rune
//! elements and never mutates it outside event handlers. Network and disk work lives in
//! `ytm-core` and runs on Rune's task pool.

mod app;
mod cli;
mod ui;

use rune::{App, AppSpec};

use crate::app::State;

const TITLE: &str = "YouTube Music";
const WINDOW_SIZE: (f32, f32) = (1120.0, 740.0);

fn main() {
    if let Some(code) = cli::run(&std::env::args().skip(1).collect::<Vec<_>>()) {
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
    let app = App::new(spec);
    let handle = app.handle();
    let ready = handle.clone();
    app.init(move || State::new(handle)).on_ready(move |_| ready.update(|s, _| s.start())).run();
}
