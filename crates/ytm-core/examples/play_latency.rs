//! Measures what a click costs, track by track: stream resolution, then mpv's time to first
//! audio. `cargo run --release -p ytm-core --example play_latency -- <seed track id> [count]
//! [--prefetch | --lead-ms <ms>]`. With `--prefetch`, each track is resolved about a second
//! before loading, as hover and next-track prefetching do. Plays muted.

#![allow(clippy::print_stdout)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use ytm_core::{Client, Player, PlayerEvent};

fn main() -> ytm_core::Result<()> {
    let mut positional = Vec::new();
    let mut lead_ms = 0u64;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if let Some(value) = arg.strip_prefix("--lead-ms=") {
            lead_ms = value.parse().unwrap_or(1000);
        } else if arg == "--lead-ms" {
            lead_ms = args.next().and_then(|value| value.parse().ok()).unwrap_or(1000);
        } else if arg == "--prefetch" {
            lead_ms = 1000;
        } else {
            positional.push(arg);
        }
    }
    let seed = positional.first().cloned().unwrap_or_else(|| "fa5IWHDbftI".into());
    let count: usize = positional.get(1).and_then(|n| n.parse().ok()).unwrap_or(15);
    let client = Client::open()?;
    let started = Instant::now();
    client.streams().warm_up()?;
    println!("warm-up {:?}  prefetch lead {} ms", started.elapsed(), lead_ms);
    let tracks = client.catalog().radio(&seed)?;

    let (tx, rx) = mpsc::channel();
    let player = Player::new(move |e| {
        tx.send(e).ok();
    })?;
    player.set_volume(0.0)?;

    let mut timings = Vec::new();
    for track in tracks.iter().take(count) {
        let started = Instant::now();
        let resolved = client.streams().resolve_with_source(&track.id);
        let resolve = started.elapsed();
        let Ok((stream, source)) = resolved else {
            println!("{}  resolve FAILED after {resolve:?}: {}", track.id, resolved.unwrap_err());
            continue;
        };
        if lead_ms > 0 {
            std::thread::sleep(Duration::from_millis(lead_ms));
        }
        while rx.try_recv().is_ok() {}
        let started = Instant::now();
        player.load(&stream)?;
        let first_audio = loop {
            match rx.recv_timeout(Duration::from_secs(30)) {
                Ok(PlayerEvent::Position(t)) if t > 0.0 => break Some(started.elapsed()),
                Ok(PlayerEvent::Failed) | Err(_) => break None,
                Ok(_) => {}
            }
        };
        if let Some(duration) = first_audio {
            timings.push(duration);
        }
        println!(
            "{}  resolve {:>7.0?}  first audio {:>9}  {source:?}  {}",
            track.id,
            resolve,
            first_audio.map_or("FAILED".into(), |d| format!("{d:.0?}")),
            track.title
        );
    }
    if !timings.is_empty() {
        timings.sort();
        let median = timings[timings.len() / 2];
        let p95 = timings[(timings.len() * 95 / 100).min(timings.len() - 1)];
        println!(
            "first audio: min {:.0?}  median {:.0?}  p95 {:.0?}  max {:.0?}  ({} ok)",
            timings[0],
            median,
            p95,
            timings[timings.len() - 1],
            timings.len()
        );
    }
    Ok(())
}
