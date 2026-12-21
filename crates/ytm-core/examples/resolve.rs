//! Prints the stream for each track ID: user agent, then URL, one pair per line.
//! `cargo run --release -p ytm-core --example resolve -- <id>...`

#![allow(clippy::print_stdout)]

use ytm_core::Client;

fn main() -> ytm_core::Result<()> {
    let client = Client::open()?;
    for id in std::env::args().skip(1) {
        let stream = client.streams().resolve(&id)?;
        println!("{}\n{}", stream.user_agent.unwrap_or_default(), stream.url);
    }
    Ok(())
}
