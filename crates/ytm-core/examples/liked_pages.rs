//! Prints how long liked songs take to show the first page and the full list:
//! `cargo run -p ytm-core --example liked_pages`

#![allow(clippy::print_stdout)]

use std::time::Instant;

use ytm_core::Client;

fn main() -> ytm_core::Result<()> {
    let client = Client::open()?;
    if !client.is_signed_in() {
        println!("not signed in");
        return Ok(());
    }
    let start = Instant::now();
    let mut pages = 0usize;
    let mut total = 0usize;
    client.catalog().liked_pages(|page| {
        pages += 1;
        if pages == 1 {
            println!("first page: {:.3} s ({} tracks)", start.elapsed().as_secs_f64(), page.len());
        }
        total += page.len();
    })?;
    println!("full list: {:.3} s ({} tracks, {} pages)", start.elapsed().as_secs_f64(), total, pages);
    Ok(())
}
