//! Fixed states for headless snapshots, so layout can be checked without a network:
//! `cargo run -- --snap target/demo.png --scene demo`.

use rune::{Live, LiveText, TextEdit};
use ytm_core::Track;

use super::{LibraryTab, State};

type Scene = (&'static str, fn(&mut State));

pub(crate) const SCENES: &[Scene] = &[("demo", demo), ("library", library)];

fn demo(s: &mut State) {
    let track = |id: &str, title: &str, artists: &str, secs| Track {
        id: id.into(),
        title: title.into(),
        artists: artists.into(),
        album: None,
        duration: Some(secs),
        cover: None,
    };
    s.browse.tracks = vec![
        track("a", "One More Time", "Daft Punk", 320),
        track("b", "Harder, Better, Faster, Stronger", "Daft Punk", 224),
        track("c", "Instant Crush (feat. Julian Casablancas)", "Daft Punk, Julian Casablancas", 337),
        track("d", "Around the World", "Daft Punk", 429),
        track("e", "Digital Love", "Daft Punk", 301),
    ];
    s.browse.title = "Songs for “daft punk”".into();
    s.browse.query = TextEdit::new("daft punk");
    s.account.signed_in = true;
    s.playback.queue = s.browse.tracks.clone();
    s.playback.current = Some(1);
    s.playback.paused = false;
    s.playback.duration = 224.0;
    s.playback.progress = Live::new(0.4);
    s.playback.elapsed = LiveText::new("1:29");
}

fn library(s: &mut State) {
    demo(s);
    s.browse.query = TextEdit::new("");
    s.browse.tab = LibraryTab::Liked;
}
