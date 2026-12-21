//! Fixed states for headless snapshots, so layout can be checked without a network:
//! `cargo run -- --snap target/demo.png --scene demo`.

use rune::{Live, LiveText, TextEdit};
use ytm_core::{Collection, CollectionKind, Shelf, ShelfItem, Track};

use super::{Page, State};

type Scene = (&'static str, fn(&mut State));

pub(crate) const SCENES: &[Scene] = &[("demo", demo), ("library", library), ("home", home), ("playlist", playlist)];

fn track(id: &str, title: &str, artists: &str, secs: u32) -> Track {
    Track {
        id: id.into(),
        title: title.into(),
        artists: artists.into(),
        album: None,
        duration: Some(secs),
        cover: None,
    }
}

fn collection(id: &str, kind: CollectionKind, title: &str, subtitle: &str) -> Collection {
    Collection { id: id.into(), kind, title: title.into(), subtitle: subtitle.into(), cover: None }
}

fn daft_tracks() -> Vec<Track> {
    vec![
        track("a", "One More Time", "Daft Punk", 320),
        track("b", "Harder, Better, Faster, Stronger", "Daft Punk", 224),
        track("c", "Instant Crush (feat. Julian Casablancas)", "Daft Punk, Julian Casablancas", 337),
        track("d", "Around the World", "Daft Punk", 429),
        track("e", "Digital Love", "Daft Punk", 301),
    ]
}

fn quick_picks() -> Vec<Track> {
    let mut tracks = daft_tracks();
    tracks.extend([
        track("f", "Veridis Quo", "Daft Punk", 345),
        track("g", "Something About Us", "Daft Punk", 232),
        track("h", "Get Lucky (feat. Pharrell Williams)", "Daft Punk, Pharrell Williams, Nile Rodgers", 369),
    ]);
    tracks
}

fn seed_playback(s: &mut State, tracks: Vec<Track>, current: usize) {
    let duration = tracks.get(current).and_then(|track| track.duration).unwrap_or(180) as f64;
    s.playback.queue = tracks;
    s.playback.current = Some(current);
    s.playback.paused = false;
    s.playback.duration = duration;
    s.playback.progress = Live::new(0.4);
    s.playback.elapsed = LiveText::new("1:29");
}

fn sample_saved() -> Vec<Collection> {
    vec![
        collection("PL_late_night", CollectionKind::Playlist, "Late Night Drive", "12 songs"),
        collection("PL_focus", CollectionKind::Playlist, "Deep Focus", "48 songs"),
        collection("MPREb_discovery", CollectionKind::Album, "Discovery", "Daft Punk • 2001"),
        collection("MPREb_ram", CollectionKind::Album, "Random Access Memories", "Daft Punk • 2013"),
        collection("PL_roadtrip", CollectionKind::Playlist, "Road Trip Classics", "36 songs"),
        collection("PL_sunday", CollectionKind::Playlist, "Sunday Morning", "24 songs"),
        collection("MPREb_justice", CollectionKind::Album, "Cross", "Justice • 2007"),
        collection("PL_workout", CollectionKind::Playlist, "Workout Mix", "19 songs"),
    ]
}

fn seed_saved(s: &mut State) {
    s.account.signed_in = true;
    s.collections.set_scene_saved(sample_saved());
}

fn demo(s: &mut State) {
    seed_saved(s);
    s.browse.query = TextEdit::new("daft punk");
    s.browse.set_results(daft_tracks(), "Songs for “daft punk”".into());
    seed_playback(s, daft_tracks(), 1);
}

fn library(s: &mut State) {
    demo(s);
    s.browse.set_liked_cache(s.playback.queue.clone());
    s.navigate(Page::Liked);
}

fn home(s: &mut State) {
    seed_saved(s);
    s.browse.query = TextEdit::new("");
    s.browse.select_tab(None);
    seed_playback(s, daft_tracks(), 1);
    let listen_again = vec![
        collection("RDsupermix", CollectionKind::Mix, "My Supermix", "Daft Punk, Justice, Fred again.."),
        collection("LM", CollectionKind::Playlist, "Liked Music", "Auto playlist"),
        collection("PL_late_night", CollectionKind::Playlist, "Late Night Drive", "12 songs"),
        collection("MPREb_discovery", CollectionKind::Album, "Discovery", "Daft Punk • 2001"),
        collection("RD_throwback", CollectionKind::Mix, "Throwback Mix", "LCD Soundsystem, Hot Chip, MGMT"),
        collection("MPREb_cross", CollectionKind::Album, "Cross", "Justice • 2007"),
        collection("RD_chill", CollectionKind::Mix, "Chill Mix", "Bonobo, Tycho, Boards of Canada"),
        collection("UC_artists", CollectionKind::Artist, "Fred again..", "Artist"),
    ];
    let mixed_for_you = vec![
        collection("RD_daft", CollectionKind::Mix, "Daft Punk Mix", "Daft Punk, Justice, SebastiAn"),
        collection("RD_electronic", CollectionKind::Mix, "Electronic Mix", "The Chemical Brothers, Fatboy Slim"),
        collection("RD_dance", CollectionKind::Mix, "Dance Party", "Calvin Harris, Dua Lipa, Purple Disco Machine"),
        collection("RD_indie", CollectionKind::Mix, "Indie Mix", "Tame Impala, Phoenix, Vampire Weekend"),
        collection("RD_focus", CollectionKind::Mix, "Focus Flow", "Ólafur Arnalds, Nils Frahm, Hania Rani"),
        collection("RD_energize", CollectionKind::Mix, "Energize", "Muse, Royal Blood, Nothing But Thieves"),
    ];
    let albums_for_you = vec![
        collection("MPREb_ram", CollectionKind::Album, "Random Access Memories", "Daft Punk • 2013"),
        collection("MPREb_memory", CollectionKind::Album, "In Rainbows", "Radiohead • 2007"),
        collection("MPREb_bloom", CollectionKind::Album, "Bloom", "Beach House • 2012"),
        collection("MPREb_currents", CollectionKind::Album, "Currents", "Tame Impala • 2015"),
        collection("MPREb_immunity", CollectionKind::Album, "Immunity", "Jon Hopkins • 2013"),
        collection("MPREb_glow", CollectionKind::Album, "The Glow", "Mitski • 2025"),
        collection("MPREb_lux", CollectionKind::Album, "Lux", "Röyksopp • 2025"),
    ];
    let recaps = vec![
        collection("PL_recap_2026", CollectionKind::Playlist, "2026 Recap", "100 songs"),
        collection("PL_recap_winter", CollectionKind::Playlist, "Winter Recap", "42 songs"),
        collection("PL_recap_summer", CollectionKind::Playlist, "Summer Recap", "61 songs"),
        collection("PL_recap_2025", CollectionKind::Playlist, "2025 Recap", "100 songs"),
    ];
    let shelves = vec![
        Shelf { title: "Listen again".into(), items: listen_again.into_iter().map(ShelfItem::Collection).collect() },
        Shelf { title: "Quick picks".into(), items: quick_picks().into_iter().map(ShelfItem::Track).collect() },
        Shelf { title: "Mixed for you".into(), items: mixed_for_you.into_iter().map(ShelfItem::Collection).collect() },
        Shelf {
            title: "Albums for you".into(),
            items: albums_for_you.into_iter().map(ShelfItem::Collection).collect(),
        },
        Shelf { title: "Recaps".into(), items: recaps.into_iter().map(ShelfItem::Collection).collect() },
    ];
    s.home.set_scene(shelves);
}

fn playlist(s: &mut State) {
    seed_saved(s);
    let collection = collection("PL_late_night", CollectionKind::Playlist, "Late Night Drive", "12 songs");
    let tracks = vec![
        track("a", "One More Time", "Daft Punk", 320),
        track("b", "Harder, Better, Faster, Stronger", "Daft Punk", 224),
        track("c", "Instant Crush (feat. Julian Casablancas)", "Daft Punk, Julian Casablancas", 337),
        track("d", "Around the World", "Daft Punk", 429),
        track("e", "Digital Love", "Daft Punk", 301),
        track("f", "Veridis Quo", "Daft Punk", 345),
        track("g", "Something About Us", "Daft Punk", 232),
        track("h", "Get Lucky (feat. Pharrell Williams)", "Daft Punk, Pharrell Williams, Nile Rodgers", 369),
        track("i", "D.A.N.C.E.", "Justice", 242),
        track("j", "Genesis", "Justice", 234),
        track("k", "Midnight City", "M83", 243),
        track("l", "Time to Pretend", "MGMT", 261),
    ];
    s.collections.set_scene_tracks(&collection.id, tracks.clone());
    seed_playback(s, tracks, 1);
    s.navigate(Page::Collection(collection));
}
