//! Downloads one short track, verifies it plays from its pinned file with mpv muted, then
//! removes the test download. `cargo run -p ytm-core --example download -- [id] [title]`

#![allow(clippy::print_stdout)]

use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use ytm_core::{Client, DownloadEvent, Error, Player, PlayerEvent, StreamSource, Track, TrackDownloadStatus};

fn main() -> ytm_core::Result<()> {
    let mut args = std::env::args().skip(1);
    let id = args.next().unwrap_or_else(|| "jNQXAC9IVRw".into());
    let title = args.next().unwrap_or_else(|| "Me at the Zoo".into());
    let track = Track {
        id: id.clone(),
        title,
        artists: "jawed".into(),
        artist_links: Vec::new(),
        album: None,
        album_id: None,
        duration: Some(19),
        cover: Some("https://i.ytimg.com/vi/jNQXAC9IVRw/hqdefault.jpg".into()),
    };
    let client = Client::open()?;
    let downloads = client.downloads();
    // Start from a clean slate for this fixed test track.
    downloads.remove_track(&id)?;

    let events = downloads.subscribe();
    let started = Instant::now();
    downloads.download_track(&track)?;
    let deadline = started + Duration::from_secs(120);
    let mut last_bytes = 0;
    loop {
        match downloads.track_status(&id) {
            TrackDownloadStatus::Downloaded => break,
            TrackDownloadStatus::Failed(err) => {
                downloads.remove_track(&id).ok();
                return Err(Error::NoStream(format!("download failed: {err}")));
            }
            _ => {}
        }
        while let Ok(event) = events.try_recv() {
            if let DownloadEvent::Progress { bytes, total, .. } = event
                && bytes != last_bytes
            {
                last_bytes = bytes;
                println!("progress {bytes}/{}", total.map_or("?".into(), |total| total.to_string()));
            }
        }
        if Instant::now() >= deadline {
            downloads.remove_track(&id).ok();
            return Err(Error::NoStream("download did not finish in 120s".into()));
        }
        thread::sleep(Duration::from_millis(50));
    }
    println!("downloaded in {:?}", started.elapsed());
    let file = downloads.local_file(&id).ok_or_else(|| Error::NoStream("no local file after download".into()))?;
    let size = std::fs::metadata(&file)?.len();
    println!("pinned file: {} ({size} bytes)", file.display());

    let (stream, source) = client.streams().resolve_with_source(&id)?;
    if source != StreamSource::DiskAudio || stream.url != file.to_string_lossy() {
        downloads.remove_track(&id).ok();
        return Err(Error::NoStream(format!("resolve did not serve the pinned file: {source:?} {}", stream.url)));
    }
    println!("resolve served pin: {source:?}, gain {:.2} dB", stream.gain_db);
    if let Some(cover) = track.cover.as_deref() {
        println!("offline cover bytes: {}", client.artwork().fetch(cover)?.len());
    }

    let (tx, rx) = mpsc::channel();
    let player = Player::new(move |event| {
        tx.send(event).ok();
    })?;
    player.set_volume(0.0)?;
    player.load(&stream)?;
    let mut played = false;
    let play_deadline = Instant::now() + Duration::from_secs(30);
    while Instant::now() < play_deadline {
        match rx.recv_timeout(Duration::from_millis(250)) {
            Ok(PlayerEvent::Position(seconds)) if seconds > 0.5 => {
                println!("playing from disk at {seconds:.1}s");
                played = true;
                break;
            }
            Ok(PlayerEvent::Failed) => break,
            Ok(_) => {}
            Err(_) => {}
        }
    }
    player.stop().ok();
    downloads.remove_track(&id)?;
    let cleaned = downloads.local_file(&id).is_none();
    println!("cleanup removed download: {cleaned}");
    if !played {
        return Err(Error::Player("pinned file did not play".into()));
    }
    Ok(())
}
