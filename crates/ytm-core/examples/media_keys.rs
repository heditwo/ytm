//! Registers with the system media controls and prints what arrives, to check media keys
//! without the app: `cargo run -p ytm-core --example media_keys`, then press a media key or run
//! `playerctl -p ytm play-pause`. Stops after 60 seconds.

#![allow(clippy::print_stdout)]

use std::sync::mpsc;
use std::time::Duration;

use ytm_core::{MediaControls, NowPlaying, PlaybackState};

fn main() -> ytm_core::Result<()> {
    let (tx, rx) = mpsc::channel();
    let controls = MediaControls::new(move |command| {
        tx.send(command).ok();
    })?;
    controls.set_now_playing(&NowPlaying {
        title: "Harder, Better, Faster, Stronger",
        artists: "Daft Punk",
        album: Some("Discovery"),
        cover_url: None,
        duration: Some(224.0),
    })?;
    controls.set_playback(PlaybackState::Playing(0.0))?;
    println!("registered; waiting for media commands");
    while let Ok(command) = rx.recv_timeout(Duration::from_secs(60)) {
        println!("{command:?}");
    }
    Ok(())
}
