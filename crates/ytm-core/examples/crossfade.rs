//! Plays two radio tracks muted (volume 0), starts a 5 s crossfade near the end of the first
//! track and logs the equal-power volume ramps, the applied volumes and the swap.
//!
//! `cargo run -p ytm-core --example crossfade`

#![allow(clippy::print_stdout)]

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use ytm_core::{Client, Player, PlayerEvent};

const CROSSFADE_SECONDS: f64 = 5.0;
const SEED_TRACK: &str = "fa5IWHDbftI";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let client = Client::open()?;
    let tracks = client.catalog().radio(SEED_TRACK)?;
    let first = tracks.first().ok_or("radio returned no tracks")?;
    let second = tracks.get(1).ok_or("radio returned only one track")?;
    println!("track 1: {} — {}", first.title, first.artists);
    println!("track 2: {} — {}", second.title, second.artists);

    let streams = client.streams();
    let first_stream = streams.resolve(&first.id)?;
    let second_stream = streams.resolve(&second.id)?;
    let (sender, receiver) = mpsc::channel();
    let player = Player::new(move |event| {
        sender.send(event).ok();
    })?;
    player.set_volume(0.0)?;
    println!("volume set to 0% (muted); crossfade gain ramps are logged with their applied volumes");
    player.load(&first_stream)?;

    let duration = loop {
        match receiver.recv_timeout(Duration::from_secs(45)) {
            Ok(PlayerEvent::Duration(d)) if d > 0.0 => break d,
            Ok(PlayerEvent::Failed) => return Err("mpv could not play the first track".into()),
            Ok(_) => {}
            Err(err) => return Err(format!("timed out waiting for duration: {err}").into()),
        }
    };
    let trigger = (duration - CROSSFADE_SECONDS).max(0.0);
    let seek_to = (trigger - 1.0).max(0.0);
    println!("first track duration {duration:.1}s; seek to {seek_to:.1}s, crossfade starts at {trigger:.1}s");
    player.seek(seek_to)?;

    loop {
        match receiver.recv_timeout(Duration::from_secs(30)) {
            Ok(PlayerEvent::Position(t)) if t >= trigger => {
                println!("position {t:.2}s reached trigger {trigger:.2}s; starting {CROSSFADE_SECONDS:.0}s crossfade");
                break;
            }
            Ok(PlayerEvent::Failed) => return Err("mpv failed while waiting for the crossfade point".into()),
            Ok(_) => {}
            Err(err) => return Err(format!("timed out waiting for the crossfade point: {err}").into()),
        }
    }

    player.crossfade_to(&second_stream, CROSSFADE_SECONDS)?;
    let started = Instant::now();
    let mut last_step: i64 = -1;
    let mut swapped = false;
    let mut incoming_at: Option<(Instant, f64)> = None;
    while started.elapsed() < Duration::from_secs(12) {
        while let Ok(event) = receiver.try_recv() {
            match event {
                PlayerEvent::Switched => {
                    swapped = true;
                    println!(
                        "SWAP at {:5.3}s: active slot now carries the incoming track",
                        started.elapsed().as_secs_f64()
                    );
                }
                PlayerEvent::Position(t) if swapped && incoming_at.is_none() && t > 0.0 => {
                    println!("SWAP confirm at {:5.3}s: incoming position {t:.2}s", started.elapsed().as_secs_f64());
                    incoming_at = Some((Instant::now(), t));
                }
                PlayerEvent::Failed => return Err("mpv failed during the crossfade".into()),
                _ => {}
            }
        }
        if let Some(snapshot) = player.crossfade_snapshot() {
            let step = (snapshot.progress * 150.0).round() as i64;
            if step != last_step && step % 5 == 0 {
                last_step = step;
                println!(
                    "ramp {:5.3}s  progress {:4.2}  out_gain {:5.3} ({:5.1}%)  in_gain {:5.3} ({:5.1}%)  applied out_volume {:4.1}  in_volume {:4.1}",
                    started.elapsed().as_secs_f64(),
                    snapshot.progress,
                    snapshot.outgoing_gain,
                    snapshot.outgoing_gain * 100.0,
                    snapshot.incoming_gain,
                    snapshot.incoming_gain * 100.0,
                    snapshot.outgoing_volume,
                    snapshot.incoming_volume
                );
            }
        }
        if swapped && incoming_at.is_some_and(|(at, _)| at.elapsed() > Duration::from_millis(500)) {
            break;
        }
        thread::sleep(Duration::from_millis(10));
    }
    if !swapped {
        return Err("crossfade did not swap in time".into());
    }
    player.stop()?;
    println!("done");
    Ok(())
}
