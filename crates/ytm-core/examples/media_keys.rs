//! Registers with the system media controls and prints what arrives, to check media keys
//! without the app: `cargo run -p ytm-core --example media_keys`, then press a media key or run
//! `busctl --user call org.mpris.MediaPlayer2.ytm /org/mpris/MediaPlayer2 ...`.
//! Stops after 60 seconds.

#![allow(clippy::print_stdout)]

use std::io::Write as _;
use std::sync::mpsc;
use std::time::Duration;

use ytm_core::{MediaCommand, MediaControls, NowPlaying, PlaybackState, RepeatMode};

fn main() -> ytm_core::Result<()> {
    let (tx, rx) = mpsc::channel();
    let controls = MediaControls::new(move |command| {
        tx.send(command).ok();
    })?;
    controls.set_now_playing(&NowPlaying {
        id: "5NV6Rdv1a3I",
        title: "Harder, Better, Faster, Stronger",
        artists: "Daft Punk, Romanthony",
        album: Some("Discovery"),
        cover_url: Some("https://lh3.googleusercontent.com/abc=w60-h60-l90-rj"),
        duration: Some(224.0),
    })?;
    controls.set_playback(PlaybackState::Playing(0.0))?;
    controls.set_volume(0.8)?;
    controls.set_shuffle(false)?;
    controls.set_repeat(RepeatMode::Off)?;
    println!("registered; waiting for media commands");
    std::io::stdout().flush().ok();
    while let Ok(command) = rx.recv_timeout(Duration::from_secs(60)) {
        println!("{command:?}");
        std::io::stdout().flush().ok();
        match command {
            MediaCommand::SetShuffle(on) => controls.set_shuffle(on)?,
            MediaCommand::SetRepeat(repeat) => controls.set_repeat(repeat)?,
            _ => {}
        }
    }
    Ok(())
}
