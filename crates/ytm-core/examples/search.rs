//! Prints a main search and an artist page: `cargo run -p ytm-core --example search`.
//! Read-only: it searches and reads pages, and never plays audio or opens a window.

#![allow(clippy::print_stdout)]

use ytm_core::{Client, SearchFilter, TopResult};

fn main() -> ytm_core::Result<()> {
    let query = std::env::args().nth(1).unwrap_or_else(|| "daft punk".into());
    let client = Client::open()?;
    let catalog = client.catalog();

    let results = catalog.search(&query)?;
    println!("search: {query}");
    if let Some(corrected) = &results.corrected_query {
        println!("  showing results for: {corrected}");
    }
    if let Some(top) = &results.top_result {
        match top {
            TopResult::Track(track) => println!("  top track: {} — {}", track.title, track.artists),
            TopResult::Album(album) => println!("  top album: {} ({})", album.title, album.subtitle),
            TopResult::Artist(artist) => println!("  top artist: {} ({})", artist.name, artist.id),
            TopResult::Playlist(playlist) => println!("  top playlist: {} ({})", playlist.title, playlist.subtitle),
        }
    }
    println!("  songs: {}", results.songs.len());
    for track in results.songs.iter().take(5) {
        let links = track.artist_links.iter().filter(|a| a.id.is_some()).count();
        println!(
            "    {} — {} [artist links: {links}, album id: {}]",
            track.title,
            track.artists,
            track.album_id.as_deref().unwrap_or("-")
        );
    }
    println!("  videos: {}", results.videos.len());
    println!("  albums: {}", results.albums.len());
    for album in results.albums.iter().take(5) {
        println!("    {} — {} ({})", album.title, album.subtitle, album.id);
    }
    println!("  artists: {}", results.artists.len());
    for artist in results.artists.iter().take(5) {
        println!("    {} ({})", artist.name, artist.id);
    }
    println!("  playlists: {}", results.playlists.len());

    for filter in [
        SearchFilter::Songs,
        SearchFilter::Videos,
        SearchFilter::Albums,
        SearchFilter::Artists,
        SearchFilter::CommunityPlaylists,
    ] {
        let filtered = catalog.search_filtered(&query, filter)?;
        println!(
            "  filter {:<20} songs {} videos {} albums {} artists {} playlists {}",
            filter.label(),
            filtered.songs.len(),
            filtered.videos.len(),
            filtered.albums.len(),
            filtered.artists.len(),
            filtered.playlists.len()
        );
    }

    let artist = results.artists.first().or(match results.top_result.as_ref() {
        Some(TopResult::Artist(artist)) => Some(artist),
        _ => None,
    });
    if let Some(artist) = artist {
        let page = catalog.artist(&artist.id)?;
        println!(
            "\nartist: {} ({}) — {} top songs, {} albums, {} singles, {} videos, {} featured, {} similar",
            page.name,
            page.id,
            page.tracks.len(),
            page.albums.len(),
            page.singles.len(),
            page.videos.len(),
            page.featured.len(),
            page.similar.len()
        );
        for track in page.tracks.iter().take(5) {
            println!("  top: {} — {}", track.title, track.artists);
        }
        for album in page.albums.iter().take(3) {
            let detail = catalog.album(&album.id)?;
            println!("  album: {} — {}", detail.title, detail.subtitle());
        }
    }
    Ok(())
}
