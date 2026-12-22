//! Prints lyrics for two tracks, showing whether YouTube Music returned timed lines.

#![allow(clippy::print_stdout)]

use ytm_core::{Client, format_duration};

fn main() -> ytm_core::Result<()> {
    let client = Client::open()?;
    for id in ["4D7u5KF7SP8", "Ays1Ux4M_oQ"] {
        let started = std::time::Instant::now();
        let lyrics = match client.lyrics().get(id) {
            Ok(lyrics) => lyrics,
            Err(err) => {
                println!("\n{id}: error {err}");
                continue;
            }
        };
        match lyrics {
            Some(lyrics) => {
                let kind = if lyrics.synced { "synced" } else { "plain" };
                println!("\n{id}: {kind}, {} lines, {} in {:?}", lyrics.lines.len(), lyrics.source, started.elapsed());
                for line in lyrics.lines.iter().take(6) {
                    if lyrics.synced {
                        println!("  {:>6}  {}", format_duration(line.start_ms / 1000), line.text);
                    } else {
                        println!("  {}", line.text);
                    }
                }
                if lyrics.synced {
                    let at = 40_000;
                    println!("  at {at} ms: {:?}", lyrics.current_line(at).map(|i| &lyrics.lines[i].text));
                }
            }
            None => println!("\n{id}: no lyrics"),
        }
    }
    Ok(())
}
