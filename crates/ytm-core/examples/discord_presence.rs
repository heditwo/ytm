//! Shows a sample track as Discord Rich Presence for a few seconds, then clears it.
//! Run it with the Discord desktop app open: `cargo run -p ytm-core --example discord_presence [seconds]`.

use std::time::Duration;

use ytm_core::{ArtistLink, DiscordNowPlaying, DiscordPresence, Track};

fn main() {
    let seconds = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(20);
    let presence = DiscordPresence::start();
    let track = Track {
        id: "5NV6Rdv1a3I".into(),
        title: "Harder, Better, Faster, Stronger".into(),
        artists: "Daft Punk".into(),
        artist_links: vec![ArtistLink { id: Some("UC_kRDKYrUlrbtrSiyu5Tflg".into()), name: "Daft Punk".into() }],
        album: Some("Discovery".into()),
        album_id: None,
        duration: Some(224),
        cover: None,
    };
    presence.set_now_playing(Some(&DiscordNowPlaying { track, position: 10.0, duration: 224.0, paused: false }));
    std::thread::sleep(Duration::from_secs(seconds));
    presence.clear();
    std::thread::sleep(Duration::from_secs(1));
}
