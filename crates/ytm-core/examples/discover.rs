//! Prints the signed-in home page and loads one playlist, album and mix from it.

#![allow(clippy::print_stdout)]

use std::time::Instant;

use ytm_core::{Client, Collection, CollectionKind, Shelf, ShelfItem};

fn main() -> ytm_core::Result<()> {
    let client = Client::open()?;
    let discover = client.discover();

    let started = Instant::now();
    let home = discover.home()?;
    println!("home: {} shelves in {:?}", home.len(), started.elapsed());
    for shelf in &home {
        print_shelf(shelf);
    }

    let started = Instant::now();
    let saved = discover.saved_collections()?;
    println!("\nsaved collections: {} in {:?}", saved.len(), started.elapsed());
    for collection in &saved {
        println!("  {:<8} {}", kind_label(collection.kind), collection.title);
    }
    println!(
        "cached: home={:?} saved={:?}",
        discover.cached_home().map(|shelves| shelves.len()),
        discover.cached_saved_collections().map(|collections| collections.len())
    );

    for kind in [CollectionKind::Playlist, CollectionKind::Album, CollectionKind::Mix] {
        let Some(collection) = find_collection(&home, kind) else {
            println!("\n{}: not found on home", kind_label(kind));
            continue;
        };
        let started = Instant::now();
        let mut first_page = None;
        let mut pages = 0usize;
        let mut total = 0usize;
        discover.tracks(collection, |tracks| {
            pages += 1;
            if first_page.is_none() {
                first_page = Some((started.elapsed(), tracks.len()));
            }
            total += tracks.len();
        })?;
        let elapsed = started.elapsed();
        let (first_time, first_count) = first_page.unwrap_or_default();
        println!(
            "\n{} {} ({}): first page {} tracks in {:?}, {} pages, {} tracks in {:?}",
            kind_label(kind),
            collection.title,
            collection.id,
            first_count,
            first_time,
            pages,
            total,
            elapsed
        );
    }
    Ok(())
}

fn print_shelf(shelf: &Shelf) {
    println!("\n{} ({} items)", shelf.title, shelf.items.len());
    for item in shelf.items.iter().take(5) {
        match item {
            ShelfItem::Track(track) => {
                println!("  track    {} — {}", track.title, track.artists);
            }
            ShelfItem::Collection(collection) => {
                println!("  {:<8} {}", kind_label(collection.kind), collection.title);
            }
        }
    }
}

fn find_collection(home: &[Shelf], kind: CollectionKind) -> Option<&Collection> {
    home.iter()
        .flat_map(|shelf| shelf.items.iter())
        .filter_map(|item| match item {
            ShelfItem::Collection(collection) if collection.kind == kind => Some(collection),
            _ => None,
        })
        .find(|collection| collection.id != "LM")
}

fn kind_label(kind: CollectionKind) -> &'static str {
    match kind {
        CollectionKind::Playlist => "playlist",
        CollectionKind::Album => "album",
        CollectionKind::Mix => "mix",
        CollectionKind::Artist => "artist",
    }
}
