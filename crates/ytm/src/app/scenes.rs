//! Fixed states for headless snapshots.

use std::time::Duration;

use rune::{Live, LiveText, TextEdit};
use ytm_core::{
    ActiveDownload, ActiveDownloadState, AlbumPage, ArtistLink, ArtistPage, ArtistSummary, AudioQuality, Collection,
    CollectionKind, DownloadedCollection, DownloadedTrack, DownloadsSnapshot, ExplorePage, GIB, Genre, LibraryData,
    LyricLine, Lyrics, SearchResults, Shelf, ShelfItem, TopResult, Track,
};

use super::{LibrarySection, Page, Release, SleepMode, State, UpdateState};

type Scene = (&'static str, fn(&mut State));

pub(crate) const SCENES: &[Scene] = &[
    ("demo", demo),
    ("seek-hover", seek_hover),
    ("settings", settings),
    ("library", library),
    ("library-page", library_page),
    ("library-page-songs", library_page_songs),
    ("library-page-artists", library_page_artists),
    ("home", home),
    ("playlist", playlist),
    ("lyrics", lyrics),
    ("explore", explore),
    ("search", search),
    ("artist", artist),
    ("album", album),
    ("downloads", downloads),
    ("offline", offline),
    ("update-available", update_available),
    ("update-ready", update_ready),
    ("update-downloading", update_downloading),
];

fn track(id: &str, title: &str, artists: &str, secs: u32) -> Track {
    Track {
        id: id.into(),
        title: title.into(),
        artists: artists.into(),
        artist_links: Vec::new(),
        album: None,
        album_id: None,
        duration: Some(secs),
        cover: None,
    }
}

fn linked_track(id: &str, title: &str, artists: &[(&str, &str)], album: Option<(&str, &str)>, secs: u32) -> Track {
    let mut item = track(id, title, &artists.iter().map(|(_, name)| *name).collect::<Vec<_>>().join(", "), secs);
    item.artist_links =
        artists.iter().map(|(id, name)| ArtistLink { id: Some((*id).to_owned()), name: (*name).to_owned() }).collect();
    if let Some((name, id)) = album {
        item.album = Some(name.to_owned());
        item.album_id = Some(id.to_owned());
    }
    item
}

fn daft_linked_tracks() -> Vec<Track> {
    vec![
        linked_track("a", "One More Time", &[("UC_daft", "Daft Punk")], Some(("Discovery", "MPREb_discovery")), 320),
        linked_track(
            "b",
            "Harder, Better, Faster, Stronger",
            &[("UC_daft", "Daft Punk")],
            Some(("Discovery", "MPREb_discovery")),
            224,
        ),
        linked_track(
            "c",
            "Instant Crush (feat. Julian Casablancas)",
            &[("UC_daft", "Daft Punk"), ("UC_julian", "Julian Casablancas")],
            Some(("Random Access Memories", "MPREb_ram")),
            337,
        ),
        linked_track("d", "Around the World", &[("UC_daft", "Daft Punk")], Some(("Homework", "MPREb_homework")), 429),
        linked_track("e", "Digital Love", &[("UC_daft", "Daft Punk")], Some(("Discovery", "MPREb_discovery")), 301),
        linked_track("f", "Veridis Quo", &[("UC_daft", "Daft Punk")], Some(("Discovery", "MPREb_discovery")), 345),
        linked_track(
            "g",
            "Something About Us",
            &[("UC_daft", "Daft Punk")],
            Some(("Discovery", "MPREb_discovery")),
            232,
        ),
        linked_track(
            "h",
            "Get Lucky (feat. Pharrell Williams)",
            &[("UC_daft", "Daft Punk"), ("UC_pharrell", "Pharrell Williams"), ("UC_nile", "Nile Rodgers")],
            Some(("Random Access Memories", "MPREb_ram")),
            369,
        ),
    ]
}

fn daft_search() -> SearchResults {
    SearchResults {
        query: "daft punk".into(),
        corrected_query: None,
        top_result: Some(TopResult::Artist(ArtistSummary {
            id: "UC_daft".into(),
            name: "Daft Punk".into(),
            cover: None,
            subscribers: Some(12_400_000),
        })),
        songs: daft_linked_tracks().into_iter().take(5).collect(),
        videos: vec![
            linked_track("v1", "Daft Punk - Get Lucky (Official Audio)", &[("UC_daft", "Daft Punk")], None, 248),
            linked_track("v2", "Daft Punk - One More Time (Official Video)", &[("UC_daft", "Daft Punk")], None, 334),
        ],
        albums: vec![
            collection("MPREb_discovery", CollectionKind::Album, "Discovery", "Daft Punk • 2001"),
            collection("MPREb_ram", CollectionKind::Album, "Random Access Memories", "Daft Punk • 2013"),
            collection("MPREb_homework", CollectionKind::Album, "Homework", "Daft Punk • 1997"),
            collection("MPREb_alive", CollectionKind::Album, "Alive 2007", "Daft Punk • 2007"),
        ],
        artists: vec![
            ArtistSummary {
                id: "UC_daft".into(),
                name: "Daft Punk".into(),
                cover: None,
                subscribers: Some(12_400_000),
            },
            ArtistSummary {
                id: "UC_justice".into(),
                name: "Justice".into(),
                cover: None,
                subscribers: Some(2_800_000),
            },
            ArtistSummary {
                id: "UC_chemical".into(),
                name: "The Chemical Brothers".into(),
                cover: None,
                subscribers: Some(3_400_000),
            },
            ArtistSummary {
                id: "UC_kavinsky".into(),
                name: "Kavinsky".into(),
                cover: None,
                subscribers: Some(1_600_000),
            },
        ],
        playlists: vec![
            collection("RD_daft_mix", CollectionKind::Mix, "Daft Punk Mix", "Daft Punk, Justice, SebastiAn"),
            collection("PL_electro", CollectionKind::Playlist, "French Touch Essentials", "YouTube Music"),
            collection("PL_robots", CollectionKind::Playlist, "Robots & Synths", "Alex • 48 songs"),
        ],
    }
}

fn daft_artist() -> ArtistPage {
    ArtistPage {
        id: "UC_daft".into(),
        name: "Daft Punk".into(),
        cover: None,
        subscribers: Some(12_400_000),
        description: Some(
            "French electronic duo Thomas Bangalter and Guy-Manuel de Homem-Christo, known for house and disco-inflected productions.".into(),
        ),
        tracks: daft_linked_tracks().into_iter().take(5).collect(),
        albums: vec![
            collection("MPREb_discovery", CollectionKind::Album, "Discovery", "Daft Punk • 2001"),
            collection("MPREb_ram", CollectionKind::Album, "Random Access Memories", "Daft Punk • 2013"),
            collection("MPREb_homework", CollectionKind::Album, "Homework", "Daft Punk • 1997"),
            collection("MPREb_alive", CollectionKind::Album, "Alive 2007", "Daft Punk • 2007"),
        ],
        singles: vec![
            collection("MPREb_starboy", CollectionKind::Album, "Starboy", "The Weeknd, Daft Punk • 2016"),
            collection("MPREb_getlucky", CollectionKind::Album, "Get Lucky", "Daft Punk • 2013"),
            collection("MPREb_extra", CollectionKind::Album, "Daft Punk (Remixes)", "Daft Punk • 2013"),
        ],
        videos: vec![
            linked_track("v1", "Get Lucky (Official Video)", &[("UC_daft", "Daft Punk")], None, 248),
            linked_track("v2", "Instant Crush (Official Video)", &[("UC_daft", "Daft Punk")], None, 337),
            linked_track("v3", "One More Time (Official Video)", &[("UC_daft", "Daft Punk")], None, 334),
        ],
        featured: vec![
            collection("PL_electro", CollectionKind::Playlist, "French Touch Essentials", "YouTube Music"),
            collection("PL_robots", CollectionKind::Playlist, "Robots & Synths", "Alex • 48 songs"),
            collection("RD_friday", CollectionKind::Mix, "Release Radar", "New music for you"),
        ],
        similar: vec![
            ArtistSummary { id: "UC_justice".into(), name: "Justice".into(), cover: None, subscribers: Some(2_800_000) },
            ArtistSummary {
                id: "UC_lcd".into(),
                name: "LCD Soundsystem".into(),
                cover: None,
                subscribers: Some(1_900_000),
            },
            ArtistSummary {
                id: "UC_chemical".into(),
                name: "The Chemical Brothers".into(),
                cover: None,
                subscribers: Some(3_400_000),
            },
            ArtistSummary { id: "UC_kavinsky".into(), name: "Kavinsky".into(), cover: None, subscribers: Some(1_600_000) },
        ],
    }
}

fn daft_album() -> AlbumPage {
    AlbumPage {
        id: "MPREb_discovery".into(),
        title: "Discovery".into(),
        cover: None,
        artists: vec![ArtistLink { id: Some("UC_daft".into()), name: "Daft Punk".into() }],
        year: Some(2001),
        track_count: 8,
        tracks: daft_linked_tracks(),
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
    s.set_scene_search(daft_search(), Vec::new());
    seed_playback(s, daft_linked_tracks(), 1);
}

fn seek_hover(s: &mut State) {
    demo(s);
    s.set_scene_seek_hover(220.0, 316.0);
}

fn settings(s: &mut State) {
    seed_saved(s);
    seed_playback(s, daft_linked_tracks(), 1);
    s.playback.crossfade_seconds = 4.0;
    s.playback.normalize_volume = true;
    s.settings_page.audio_quality = AudioQuality::High;
    s.settings_page.report_history = true;
    s.settings_page.cache_limit_bytes = 2 * GIB;
    s.settings_page.cache_bytes = 812 * 1024 * 1024;
    s.settings_page.cache_loaded = true;
    s.set_scene_sleep(SleepMode::Minutes(30), Duration::from_secs(18 * 60 + 42));
    s.navigate(Page::Settings);
}

fn search(s: &mut State) {
    seed_saved(s);
    s.set_scene_search(
        daft_search(),
        vec![
            "daft punk".into(),
            "daft punk get lucky".into(),
            "daft punk one more time".into(),
            "daft punk instant crush".into(),
            "daft punk veridis quo".into(),
        ],
    );
    seed_playback(s, daft_linked_tracks(), 1);
}

fn artist(s: &mut State) {
    seed_saved(s);
    s.artist.set_scene_artist(daft_artist());
    seed_playback(s, daft_linked_tracks(), 0);
    s.navigate(Page::Artist("UC_daft".into()));
}

fn album(s: &mut State) {
    seed_saved(s);
    let tracks = daft_linked_tracks();
    let page = AlbumPage { track_count: tracks.len() as u16, tracks, ..daft_album() };
    s.artist.set_scene_album(page);
    seed_playback(s, daft_linked_tracks(), 0);
    s.navigate(Page::Album("MPREb_discovery".into()));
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
    s.collections.mark_scene_owned(&collection.id);
    seed_playback(s, tracks, 1);
    s.navigate(Page::Collection(collection));
}

fn lyrics_scene_lines() -> Lyrics {
    let lines = [
        (0, "♪"),
        (31_650, "Like the legend of the phoenix"),
        (35_840, "All ends with beginnings"),
        (40_200, "What keeps the planet spinning"),
        (44_240, "The force from the beginning (huh, look)"),
        (52_000, ""),
        (58_000, "We've come too far"),
        (62_000, "To give up who we are"),
        (66_000, "So let's raise the bar"),
        (70_000, "And our cups to the stars"),
        (78_000, ""),
        (84_000, "She's up all night 'til the sun"),
        (88_000, "I'm up all night to get some"),
        (92_000, "She's up all night for good fun"),
        (96_000, "I'm up all night to get lucky"),
        (100_000, "We're up all night 'til the sun"),
        (104_000, "We're up all night to get some"),
        (108_000, "We're up all night for good fun"),
        (112_000, "We're up all night to get lucky"),
    ];
    Lyrics {
        lines: lines.iter().map(|(start_ms, text)| LyricLine { start_ms: *start_ms, text: (*text).into() }).collect(),
        synced: true,
        source: "Source: Musixmatch".into(),
    }
}

fn lyrics(s: &mut State) {
    home(s);
    seed_playback(s, quick_picks(), 7);
    s.playback.progress = Live::new(0.125);
    s.playback.elapsed = LiveText::new("0:46");
    s.set_scene_lyrics("h", Some(lyrics_scene_lines()), 46_000);
}

fn explore(s: &mut State) {
    seed_saved(s);
    s.browse.query = TextEdit::new("");
    s.browse.select_tab(None);
    seed_playback(s, daft_tracks(), 1);
    let new_albums = vec![
        collection("MPREb_ram", CollectionKind::Album, "Random Access Memories", "Daft Punk • 2013"),
        collection("MPREb_memory", CollectionKind::Album, "In Rainbows", "Radiohead • 2007"),
        collection("MPREb_bloom", CollectionKind::Album, "Bloom", "Beach House • 2012"),
        collection("MPREb_currents", CollectionKind::Album, "Currents", "Tame Impala • 2015"),
        collection("MPREb_immunity", CollectionKind::Album, "Immunity", "Jon Hopkins • 2013"),
        collection("MPREb_glow", CollectionKind::Album, "The Glow", "Mitski • 2025"),
        collection("MPREb_lux", CollectionKind::Album, "Lux", "Röyksopp • 2025"),
        collection("MPREb_justice", CollectionKind::Album, "Cross", "Justice • 2007"),
    ];
    let new_videos = vec![
        track("v1", "Get Lucky (feat. Pharrell Williams)", "Daft Punk, Pharrell Williams, Nile Rodgers", 369),
        track("v2", "Instant Crush (feat. Julian Casablancas)", "Daft Punk, Julian Casablancas", 337),
        track("v3", "Midnight City", "M83", 243),
        track("v4", "D.A.N.C.E.", "Justice", 242),
        track("v5", "Time to Pretend", "MGMT", 261),
        track("v6", "Electric Feel", "MGMT", 229),
        track("v7", "Genesis", "Justice", 234),
        track("v8", "One More Time", "Daft Punk", 320),
    ];
    let top_songs = new_videos.iter().take(6).cloned().collect::<Vec<_>>();
    let top_artists = vec![
        collection("UC_daft", CollectionKind::Artist, "Daft Punk", "Artist"),
        collection("UC_justice", CollectionKind::Artist, "Justice", "Artist"),
        collection("UC_m83", CollectionKind::Artist, "M83", "Artist"),
        collection("UC_mgmt", CollectionKind::Artist, "MGMT", "Artist"),
        collection("UC_lcd", CollectionKind::Artist, "LCD Soundsystem", "Artist"),
        collection("UC_hotchip", CollectionKind::Artist, "Hot Chip", "Artist"),
        collection("UC_phoenix", CollectionKind::Artist, "Phoenix", "Artist"),
    ];
    let shelves = vec![
        Shelf { title: "Top songs".into(), items: top_songs.into_iter().map(ShelfItem::Track).collect() },
        Shelf { title: "New albums".into(), items: new_albums.into_iter().map(ShelfItem::Collection).collect() },
        Shelf { title: "Top artists".into(), items: top_artists.into_iter().map(ShelfItem::Collection).collect() },
        Shelf { title: "New videos".into(), items: new_videos.into_iter().map(ShelfItem::Track).collect() },
    ];
    let genres = vec![
        Genre { id: "g_pop".into(), name: "Pop".into(), is_mood: false, color: Some(0xFFE8465A) },
        Genre { id: "g_chill".into(), name: "Chill".into(), is_mood: true, color: Some(0xFF3D9BE9) },
        Genre { id: "g_rock".into(), name: "Rock".into(), is_mood: false, color: Some(0xFFD97A2B) },
        Genre { id: "g_energy".into(), name: "Energy".into(), is_mood: true, color: Some(0xFFE2B33A) },
        Genre { id: "g_hiphop".into(), name: "Hip-hop & rap".into(), is_mood: false, color: Some(0xFF8A63D2) },
        Genre { id: "g_focus".into(), name: "Focus".into(), is_mood: true, color: Some(0xFF3BB273) },
        Genre { id: "g_electronic".into(), name: "Electronic".into(), is_mood: false, color: Some(0xFF33B5C7) },
        Genre { id: "g_workout".into(), name: "Workout".into(), is_mood: true, color: Some(0xFFE0567A) },
        Genre { id: "g_jazz".into(), name: "Jazz".into(), is_mood: false, color: Some(0xFFC49A52) },
        Genre { id: "g_sleep".into(), name: "Sleep".into(), is_mood: true, color: Some(0xFF5267B8) },
    ];
    s.explore.set_scene(ExplorePage { shelves, genres });
    s.navigate(Page::Explore);
}

fn downloads(s: &mut State) {
    seed_saved(s);
    let tracks = daft_linked_tracks();
    let downloaded_tracks = vec![
        DownloadedTrack {
            track: tracks[0].clone(),
            size: 4_800_000,
            collection_ids: vec!["MPREb_discovery".into()],
            individual: false,
        },
        DownloadedTrack {
            track: tracks[1].clone(),
            size: 8_200_000,
            collection_ids: vec!["MPREb_discovery".into()],
            individual: false,
        },
        DownloadedTrack {
            track: tracks[2].clone(),
            size: 9_100_000,
            collection_ids: vec!["MPREb_discovery".into()],
            individual: false,
        },
        DownloadedTrack { track: tracks[3].clone(), size: 12_400_000, collection_ids: Vec::new(), individual: true },
        DownloadedTrack { track: tracks[4].clone(), size: 7_300_000, collection_ids: Vec::new(), individual: true },
    ];
    let collections = vec![DownloadedCollection {
        collection: collection("MPREb_discovery", CollectionKind::Album, "Discovery", "Daft Punk • 2001"),
        track_ids: tracks.iter().take(5).map(|track| track.id.clone()).collect(),
        downloaded: 3,
    }];
    let active = vec![
        ActiveDownload {
            track: tracks[5].clone(),
            collection_ids: vec!["MPREb_discovery".into()],
            bytes: 5_600_000,
            total: Some(9_400_000),
            state: ActiveDownloadState::Downloading,
        },
        ActiveDownload {
            track: tracks[6].clone(),
            collection_ids: vec!["MPREb_discovery".into()],
            bytes: 0,
            total: None,
            state: ActiveDownloadState::Queued,
        },
    ];
    let total_bytes = downloaded_tracks.iter().map(|entry| entry.size).sum();
    s.downloads.set_scene(DownloadsSnapshot { tracks: downloaded_tracks, collections, active, total_bytes });
    seed_playback(s, tracks, 0);
    s.navigate(Page::Downloads);
}

fn offline(s: &mut State) {
    home(s);
    s.offline = true;
}

const SCENE_RELEASE_NOTES: &str = "https://github.com/heditwo/ytm/releases/tag/v0.3.0";

fn scene_release() -> Release {
    Release::new("0.3.0", SCENE_RELEASE_NOTES)
}

fn update_available(s: &mut State) {
    settings(s);
    s.set_scene_update(UpdateState::Available(scene_release()), None, false);
}

fn update_ready(s: &mut State) {
    settings(s);
    s.set_scene_update(UpdateState::Ready(scene_release()), None, true);
}

fn update_downloading(s: &mut State) {
    settings(s);
    s.set_scene_update(UpdateState::Downloading { pct: 42 }, Some(scene_release()), true);
}

fn library_scene_data() -> LibraryData {
    LibraryData {
        playlists: vec![
            collection("PL_late_night", CollectionKind::Playlist, "Late Night Drive", "12 songs"),
            collection("LM", CollectionKind::Playlist, "Liked Music", "Auto playlist"),
            collection("PL_focus", CollectionKind::Playlist, "Deep Focus", "48 songs"),
            collection("PL_roadtrip", CollectionKind::Playlist, "Road Trip Classics", "36 songs"),
            collection("PL_sunday", CollectionKind::Playlist, "Sunday Morning", "24 songs"),
            collection("PL_workout", CollectionKind::Playlist, "Workout Mix", "19 songs"),
            collection("PL_electro", CollectionKind::Playlist, "French Touch Essentials", "YouTube Music"),
            collection("PL_robots", CollectionKind::Playlist, "Robots & Synths", "48 songs"),
            collection("PL_sample", CollectionKind::Playlist, "Sample Platter", "15 songs"),
            collection("PL_kpop", CollectionKind::Playlist, "K-pop Favorites", "12 songs"),
        ],
        albums: vec![
            collection("MPREb_discovery", CollectionKind::Album, "Discovery", "Daft Punk • 2001"),
            collection("MPREb_ram", CollectionKind::Album, "Random Access Memories", "Daft Punk • 2013"),
            collection("MPREb_homework", CollectionKind::Album, "Homework", "Daft Punk • 1997"),
            collection("MPREb_cross", CollectionKind::Album, "Cross", "Justice • 2007"),
            collection("MPREb_bloom", CollectionKind::Album, "Bloom", "Beach House • 2012"),
        ],
        songs: quick_picks(),
        artists: vec![
            ArtistSummary {
                id: "UC_daft".into(),
                name: "Daft Punk".into(),
                cover: None,
                subscribers: Some(12_400_000),
            },
            ArtistSummary {
                id: "UC_justice".into(),
                name: "Justice".into(),
                cover: None,
                subscribers: Some(2_800_000),
            },
            ArtistSummary { id: "UC_m83".into(), name: "M83".into(), cover: None, subscribers: Some(1_700_000) },
            ArtistSummary { id: "UC_mgmt".into(), name: "MGMT".into(), cover: None, subscribers: Some(4_100_000) },
            ArtistSummary {
                id: "UC_lcd".into(),
                name: "LCD Soundsystem".into(),
                cover: None,
                subscribers: Some(1_900_000),
            },
            ArtistSummary { id: "UC_glass".into(), name: "Glass Beach".into(), cover: None, subscribers: Some(49_700) },
        ],
        podcasts: vec![
            collection("PL_pod_1", CollectionKind::Playlist, "The Music Show", "Podcast • Channel"),
            collection("PL_pod_2", CollectionKind::Playlist, "Studio Stories", "Podcast • Channel"),
        ],
        upload_tracks: Vec::new(),
        upload_albums: Vec::new(),
    }
}

fn library_page(s: &mut State) {
    seed_saved(s);
    seed_playback(s, daft_linked_tracks(), 1);
    s.set_scene_library(library_scene_data());
    s.navigate(Page::Library);
}

fn library_page_songs(s: &mut State) {
    library_page(s);
    s.library_page.section = LibrarySection::Songs;
}

fn library_page_artists(s: &mut State) {
    library_page(s);
    s.library_page.section = LibrarySection::Artists;
}
