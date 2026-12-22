//! Prints the account's YouTube Music history, checks play reporting, and removes entries.
//!
//! `cargo run --example history` prints the last played track and history entries
//! (`YTM_HISTORY_COUNT`, default 5).
//! `cargo run --example history -- --report <track_id> [seconds]` resolves a track, sends its
//! playback and watchtime pings, and checks that it moves to the top of the history.
//! `cargo run --example history -- --remove <track_id>` prints the history before and after
//! removing the newest entry for that track.

#![allow(clippy::print_stdout)]

use std::time::Duration;

use ytm_core::{Client, Track};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let client = Client::open()?;
    if !client.is_signed_in() {
        println!("Not signed in; YouTube history is unavailable.");
        return Ok(());
    }
    if let Some(index) = args.iter().position(|arg| arg == "--remove") {
        let id = args.get(index + 1).ok_or("usage: history --remove <track_id>")?;
        println!("Before removal:");
        print_history(&client)?;
        if client.catalog().remove_from_history(id)? {
            println!("Removed {id} from YouTube Music history.");
            std::thread::sleep(Duration::from_secs(6));
        } else {
            println!("No history entry for {id}.");
        }
        println!("After removal:");
        return print_history(&client);
    }
    if let Some(index) = args.iter().position(|arg| arg == "--report") {
        let id = args.get(index + 1).ok_or("usage: history --report <track_id> [seconds]")?;
        let seconds: f64 = args.get(index + 2).and_then(|value| value.parse().ok()).unwrap_or(180.0);
        client.streams().resolve(id)?;
        client.streams().report_started(id);
        std::thread::sleep(Duration::from_secs(3));
        client.streams().report_stopped(id, seconds);
        println!("Reported {id} ({seconds} s); waiting for history to update...");
        std::thread::sleep(Duration::from_secs(10));
    }
    print_history(&client)
}

fn print_history(client: &Client) -> Result<(), Box<dyn std::error::Error>> {
    match client.catalog().last_played()? {
        Some(track) => println!("Last played: {}", describe(&track)),
        None => println!("Last played: none"),
    }
    let count: usize = std::env::var("YTM_HISTORY_COUNT").ok().and_then(|n| n.parse().ok()).unwrap_or(5);
    println!("First {count} history entries:");
    for (index, track) in client.catalog().recently_played(count)?.iter().enumerate() {
        println!("  {}. {}", index + 1, describe(track));
    }
    Ok(())
}

fn describe(track: &Track) -> String {
    format!("{} — {} ({})", track.title, track.artists, track.id)
}
