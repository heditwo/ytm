//! Prints the number of items in each Library section from the signed-in account:
//! `cargo run -p ytm-core --example library_live`

#![allow(clippy::print_stdout)]

use std::time::Instant;

use ytm_core::Client;

fn main() -> ytm_core::Result<()> {
    let client = Client::open()?;
    if !client.is_signed_in() {
        println!("not signed in");
        return Ok(());
    }
    let started = Instant::now();
    let library = client.user_library().library()?;
    println!("loaded in {:.2} s", started.elapsed().as_secs_f64());
    println!("playlists: {}", library.playlists.len());
    println!("albums: {}", library.albums.len());
    println!("songs: {}", library.songs.len());
    println!("artists: {}", library.artists.len());
    println!("podcasts: {}", library.podcasts.len());
    println!("uploads: {} tracks, {} albums", library.upload_tracks.len(), library.upload_albums.len());
    println!("cached: {}", client.user_library().cached().is_some());
    Ok(())
}
