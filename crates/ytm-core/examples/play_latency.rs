//! Measures per-track resolve time and mpv time to first audio; plays muted.
//! `cargo run --release -p ytm-core --example play_latency -- <seed id> [count] [--prefetch | --lead-ms <ms>]`
//! `--rapid-skip [--skip-ms <ms>]` starts the next queued track on a timer, abandoning unfinished work.

#![allow(clippy::print_stdout)]

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use ytm_core::{Client, Player, PlayerEvent, StreamSource};

struct Row {
    id: String,
    title: String,
    resolve: Option<Duration>,
    first_audio: Option<Duration>,
    source: Option<StreamSource>,
    error: Option<String>,
}

fn main() -> ytm_core::Result<()> {
    let mut positional = Vec::new();
    let mut lead_ms = 0u64;
    let mut rapid_skip = false;
    let mut skip_ms = 1500u64;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if let Some(value) = arg.strip_prefix("--lead-ms=") {
            lead_ms = value.parse().unwrap_or(1000);
        } else if arg == "--lead-ms" {
            lead_ms = args.next().and_then(|value| value.parse().ok()).unwrap_or(1000);
        } else if arg == "--prefetch" {
            lead_ms = 1000;
        } else if let Some(value) = arg.strip_prefix("--skip-ms=") {
            skip_ms = value.parse().unwrap_or(1500);
        } else if arg == "--skip-ms" {
            skip_ms = args.next().and_then(|value| value.parse().ok()).unwrap_or(1500);
        } else if arg == "--rapid-skip" {
            rapid_skip = true;
        } else {
            positional.push(arg);
        }
    }
    let seed = positional.first().cloned().unwrap_or_else(|| "fa5IWHDbftI".into());
    let count: usize = positional.get(1).and_then(|n| n.parse().ok()).unwrap_or(15);
    let client = Arc::new(Client::open()?);
    let started = Instant::now();
    client.streams().warm_up()?;
    println!(
        "warm-up {:?}  prefetch lead {} ms{}",
        started.elapsed(),
        lead_ms,
        if rapid_skip { format!("  rapid skip {skip_ms} ms") } else { String::new() }
    );
    let tracks: Vec<_> = client.catalog().radio(&seed)?.into_iter().take(count).collect();
    if rapid_skip {
        run_rapid_skip(client, &tracks, skip_ms)?;
    } else {
        run_sequential(client, &tracks, lead_ms)?;
    }
    Ok(())
}

fn run_sequential(client: Arc<Client>, tracks: &[ytm_core::Track], lead_ms: u64) -> ytm_core::Result<()> {
    let (tx, rx) = mpsc::channel();
    let player = Player::new(move |e| {
        tx.send(e).ok();
    })?;
    player.set_volume(0.0)?;

    let mut first_audio_timings = Vec::new();
    let mut resolve_timings = Vec::new();
    for track in tracks {
        let started = Instant::now();
        let resolved = client.streams().resolve_with_source(&track.id);
        let resolve = started.elapsed();
        let Ok((stream, source)) = resolved else {
            println!("{}  resolve FAILED after {resolve:?}: {}", track.id, resolved.unwrap_err());
            continue;
        };
        resolve_timings.push(resolve);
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
            first_audio_timings.push(duration);
        }
        println!(
            "{}  resolve {:>7.0?}  first audio {:>9}  {source:?}  {}",
            track.id,
            resolve,
            first_audio.map_or("FAILED".into(), |d| format!("{d:.0?}")),
            track.title
        );
    }
    summarize("resolve", &mut resolve_timings);
    summarize("first audio", &mut first_audio_timings);
    Ok(())
}

enum Event {
    Player(PlayerEvent),
    Resolved { seq: u64, resolve: Duration, source: StreamSource },
    ResolveFailed { seq: u64, resolve: Duration, error: String },
    Loaded { seq: u64 },
    LoadFailed { seq: u64, error: String },
}

struct Current {
    seq: u64,
    click_at: Instant,
    resolve: Option<Duration>,
    first_audio: Option<Duration>,
    source: Option<StreamSource>,
    loaded: bool,
    error: Option<String>,
}

fn run_rapid_skip(client: Arc<Client>, tracks: &[ytm_core::Track], skip_ms: u64) -> ytm_core::Result<()> {
    let (tx, rx) = mpsc::channel::<Event>();
    let player_tx = tx.clone();
    let player = Arc::new(Player::new(move |e| {
        player_tx.send(Event::Player(e)).ok();
    })?);
    player.set_volume(0.0)?;
    let latest = Arc::new(AtomicU64::new(0));
    let load_lock = Arc::new(Mutex::new(()));
    let interval = Duration::from_millis(skip_ms);
    let mut next_click = Instant::now();
    let mut next_index = 0usize;
    let mut current: Option<Current> = None;
    let mut rows: Vec<Option<Row>> = (0..tracks.len()).map(|_| None).collect();

    loop {
        let now = Instant::now();
        let clicked = next_index < tracks.len() && now >= next_click;
        if clicked {
            if let Some(row) = current.take() {
                finish_row(&tracks[row.seq as usize - 1], row, &mut rows);
            }
            let seq = next_index as u64 + 1;
            latest.store(seq, Ordering::SeqCst);
            let click_at = Instant::now();
            current = Some(Current {
                seq,
                click_at,
                resolve: None,
                first_audio: None,
                source: None,
                loaded: false,
                error: None,
            });
            let next_id = tracks.get(next_index + 1).map(|track| track.id.clone());
            spawn_start(&client, &player, &load_lock, &latest, &tx, tracks[next_index].id.clone(), next_id, seq);
            next_index += 1;
            next_click = click_at + interval;
            continue;
        }
        let done = next_index >= tracks.len();
        let deadline = current.as_ref().map(|c| c.click_at + Duration::from_secs(5));
        if done
            && current
                .as_ref()
                .is_none_or(|c| c.first_audio.is_some() || c.error.is_some() || deadline.is_some_and(|d| now >= d))
        {
            if let Some(row) = current.take() {
                finish_row(&tracks[row.seq as usize - 1], row, &mut rows);
            }
            break;
        }
        let wait = if next_index < tracks.len() {
            next_click.saturating_duration_since(Instant::now()).min(Duration::from_millis(50))
        } else {
            Duration::from_millis(50)
        };
        match rx.recv_timeout(wait) {
            Ok(event) => handle_event(event, &mut current),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    let mut timings = Vec::new();
    let mut resolve_timings = Vec::new();
    for (index, row) in rows.iter_mut().enumerate() {
        let Some(row) = row.take() else { continue };
        if let Some(resolve) = row.resolve {
            resolve_timings.push(resolve);
        }
        if let Some(duration) = row.first_audio {
            timings.push(duration);
        }
        println!(
            "{:>2} {}  resolve {:>9}  first audio {:>9}  {:?}  {}{}",
            index + 1,
            row.id,
            row.resolve.map_or("FAILED".into(), |d| format!("{d:.0?}")),
            row.first_audio.map_or("NOT STARTED".into(), |d| format!("{d:.0?}")),
            row.source,
            row.title,
            row.error.map_or(String::new(), |e| format!("  ({e})"))
        );
    }
    summarize("resolve", &mut resolve_timings);
    summarize("first audio", &mut timings);
    Ok(())
}

fn handle_event(event: Event, current: &mut Option<Current>) {
    match event {
        Event::Player(PlayerEvent::Position(t)) if t > 0.0 => {
            if let Some(cur) = current.as_mut()
                && cur.loaded
                && cur.first_audio.is_none()
            {
                cur.first_audio = Some(cur.click_at.elapsed());
            }
        }
        Event::Resolved { seq, resolve, source } => {
            if let Some(cur) = current.as_mut()
                && cur.seq == seq
            {
                cur.resolve = Some(resolve);
                cur.source = Some(source);
            }
        }
        Event::ResolveFailed { seq, resolve, error } => {
            if let Some(cur) = current.as_mut()
                && cur.seq == seq
            {
                cur.resolve = None;
                cur.error = Some(format!("resolve failed after {resolve:.0?}: {error}"));
            }
        }
        Event::Loaded { seq } => {
            if let Some(cur) = current.as_mut()
                && cur.seq == seq
            {
                cur.loaded = true;
            }
        }
        Event::LoadFailed { seq, error } => {
            if let Some(cur) = current.as_mut()
                && cur.seq == seq
            {
                cur.error = Some(format!("load failed: {error}"));
            }
        }
        _ => {}
    }
}

fn finish_row(track: &ytm_core::Track, cur: Current, rows: &mut [Option<Row>]) {
    rows[cur.seq as usize - 1] = Some(Row {
        id: track.id.clone(),
        title: track.title.clone(),
        resolve: cur.resolve,
        first_audio: cur.first_audio,
        source: cur.source,
        error: cur.error,
    });
}

#[allow(clippy::too_many_arguments)]
fn spawn_start(
    client: &Arc<Client>,
    player: &Arc<Player>,
    load_lock: &Arc<Mutex<()>>,
    latest: &Arc<AtomicU64>,
    tx: &mpsc::Sender<Event>,
    id: String,
    next_id: Option<String>,
    seq: u64,
) {
    let client = Arc::clone(client);
    let player = Arc::clone(player);
    let load_lock = Arc::clone(load_lock);
    let latest = Arc::clone(latest);
    let tx = tx.clone();
    std::thread::spawn(move || {
        let started = Instant::now();
        let resolved = client.streams().resolve_with_source(&id);
        let resolve = started.elapsed();
        let (stream, source) = match resolved {
            Ok(resolved) => resolved,
            Err(err) => {
                tx.send(Event::ResolveFailed { seq, resolve, error: err.to_string() }).ok();
                return;
            }
        };
        tx.send(Event::Resolved { seq, resolve, source }).ok();
        if latest.load(Ordering::SeqCst) != seq {
            return;
        }
        let result = {
            let _loading = load_lock.lock().unwrap_or_else(|err| err.into_inner());
            if latest.load(Ordering::SeqCst) != seq {
                return;
            }
            player.load(&stream)
        };
        match result {
            Ok(()) => {
                tx.send(Event::Loaded { seq }).ok();
                if let Some(next_id) = next_id
                    && latest.load(Ordering::SeqCst) == seq
                {
                    let prefetch_client = Arc::clone(&client);
                    std::thread::spawn(move || {
                        let _ = prefetch_client.streams().resolve(&next_id);
                    });
                }
            }
            Err(err) => {
                tx.send(Event::LoadFailed { seq, error: err.to_string() }).ok();
            }
        }
    });
}

fn summarize(label: &str, timings: &mut [Duration]) {
    if timings.is_empty() {
        return;
    }
    timings.sort();
    let len = timings.len();
    let median = timings[len / 2];
    let p90 = timings[(len * 9 / 10).min(len - 1)];
    let p95 = timings[(len * 95 / 100).min(len - 1)];
    println!(
        "{label}: min {:.0?}  median {:.0?}  p90 {:.0?}  p95 {:.0?}  max {:.0?}  ({} ok)",
        timings[0],
        median,
        p90,
        p95,
        timings[len - 1],
        len
    );
}
