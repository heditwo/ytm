//! Exercises the network and playback paths without the UI:
//! `cargo run -p ytm-core --example probe -- "query"`. Plays muted.

#![allow(clippy::print_stdout)]

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use ytm_core::{Client, Error, Player, PlayerEvent, StreamSource};

fn main() -> ytm_core::Result<()> {
    let query = std::env::args().nth(1).unwrap_or_else(|| "daft punk".into());
    let client = Client::open()?;
    println!("signed in: {}", client.is_signed_in());

    let tracks = client.catalog().search(&query)?;
    for t in tracks.iter().take(5) {
        println!("{}  {} — {}", t.id, t.title, t.artists);
    }
    let first = tracks.first().ok_or_else(|| Error::NoStream(format!("no results for {query}")))?;
    println!("radio: {} tracks", client.catalog().radio(&first.id)?.len());
    if let Some(cover) = &first.cover {
        println!("cover: {} bytes", client.artwork().fetch(cover)?.len());
    }

    let started = Instant::now();
    client.streams().warm_up()?;
    println!("challenge solver ready in {:?}", started.elapsed());

    let started = Instant::now();
    let (stream, source) = client.streams().resolve_with_source(&first.id)?;
    let itag = stream.url.split(['?', '&']).find_map(|p| p.strip_prefix("itag=")).unwrap_or("?");
    println!("first resolve {}: {source:?} in {:?} (format {itag})", first.id, started.elapsed());

    client.streams().clear_memory_cache();
    let started = Instant::now();
    let (_, source) = client.streams().resolve_with_source(&first.id)?;
    println!(
        "second resolve: {source:?} in {:?} (disk URL cache: {})",
        started.elapsed(),
        source == StreamSource::DiskUrl
    );

    client.streams().keep(&first.id);
    let download_started = Instant::now();
    let local_stream = loop {
        let resolve_started = Instant::now();
        let (candidate, source) = client.streams().resolve_with_source(&first.id)?;
        let resolve_time = resolve_started.elapsed();
        if source == StreamSource::DiskAudio {
            println!("third resolve: {source:?} in {resolve_time:?} -> {}", candidate.url);
            break candidate;
        }
        if download_started.elapsed() > Duration::from_secs(60) {
            return Err(Error::NoStream(format!("audio cache for {} did not finish in 60s", first.id)));
        }
        thread::sleep(Duration::from_millis(100));
    };
    println!("audio cache ready after {:?}", download_started.elapsed());
    println!("local audio file exists: {}", std::path::Path::new(&local_stream.url).is_file());

    let (tx, rx) = mpsc::channel();
    let player = Player::new(move |e| {
        tx.send(e).ok();
    })?;
    player.set_volume(0.0)?;
    player.load(&local_stream)?;
    let mut seeked = false;
    for event in rx {
        match event {
            PlayerEvent::Position(t) if t > 2.0 && !seeked => {
                println!("playing from local file at {t:.1}s; seeking to 120s");
                player.seek(120.0)?;
                seeked = true;
            }
            PlayerEvent::Position(t) if t > 122.0 => {
                println!("playing from local file at {t:.1}s");
                return Ok(());
            }
            PlayerEvent::Ended => {
                println!("track ended");
                return Ok(());
            }
            PlayerEvent::Failed => return Err(Error::Player("could not play the local file".into())),
            _ => {}
        }
    }
    Ok(())
}
