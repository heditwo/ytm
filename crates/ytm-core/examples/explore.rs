//! Prints the Explore page and the first genre page, with their disk cache states.

#![allow(clippy::print_stdout)]

use ytm_core::Client;

fn main() -> ytm_core::Result<()> {
    let client = Client::open()?;
    let started = std::time::Instant::now();
    let page = client.explore().explore()?;
    println!("explore in {:?}", started.elapsed());
    for shelf in &page.shelves {
        println!("  {:<18} {} items", shelf.title, shelf.items.len());
        for item in shelf.items.iter().take(3) {
            match item {
                ytm_core::ShelfItem::Track(track) => println!("    track      {} — {}", track.title, track.artists),
                ytm_core::ShelfItem::Collection(collection) => {
                    println!(
                        "    {:<10} {} ({})",
                        format!("{:?}", collection.kind).to_lowercase(),
                        collection.title,
                        collection.id
                    );
                }
            }
        }
    }
    println!("  moods and genres: {}", page.genres.len());
    for genre in page.genres.iter().take(8) {
        println!("    {} {}", if genre.is_mood { "mood " } else { "genre" }, genre.name);
    }
    println!("cached explore: {:?}", client.explore().cached_explore().map(|page| page.shelves.len()));
    if let Some(genre) = page.genres.first() {
        let started = std::time::Instant::now();
        let genre_page = client.explore().genre(&genre.id)?;
        println!("\ngenre {} in {:?}: {} sections", genre_page.title, started.elapsed(), genre_page.shelves.len());
        for shelf in genre_page.shelves.iter().take(3) {
            println!("  {:<28} {} items", shelf.title, shelf.items.len());
        }
        println!("cached genre: {:?}", client.explore().cached_genre(&genre.id).map(|page| page.shelves.len()));
    }
    Ok(())
}
