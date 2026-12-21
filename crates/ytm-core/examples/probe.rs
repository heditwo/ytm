//! Exercises the network and playback paths without the UI:
//! `cargo run -p ytm-core --example probe -- "query"`. Plays muted.

#![allow(clippy::print_stdout)]

use std::sync::mpsc;
use std::time::Instant;

use ytm_core::{Client, Error, Player, PlayerEvent};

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
    let stream = client.streams().resolve(&first.id)?;
    println!("stream resolved in {:?}", started.elapsed());

    let (tx, rx) = mpsc::channel();
    let player = Player::new(move |e| {
        tx.send(e).ok();
    })?;
    player.set_volume(0.0)?;
    player.load(&stream)?;
    let mut seeked = false;
    for event in rx {
        match event {
            PlayerEvent::Position(t) if t > 2.0 && !seeked => {
                println!("playing at {t:.1}s; seeking past the first MiB");
                player.seek(120.0)?;
                seeked = true;
            }
            PlayerEvent::Position(t) if t > 122.0 => {
                println!("playing at {t:.1}s");
                return Ok(());
            }
            PlayerEvent::Failed => return Err(Error::Player("could not play the stream".into())),
            _ => {}
        }
    }
    Ok(())
}
