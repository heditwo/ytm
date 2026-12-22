use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::time::{Duration, Instant};

use rune::{Image, ImageCache, Waker};

use super::{State, TrackList, spawn};

const MAX_IMAGES: usize = 256;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_FETCHES: usize = 6;
const MAX_WAITING: usize = 256;
const KEEP_VISIBLE_AGE: Duration = Duration::from_secs(5);
const IDLE_IMAGE_AGE: Duration = Duration::from_secs(60);

struct ArtworkEntry {
    image: Option<Image>,
    weight: usize,
    last_used: Cell<Instant>,
}

/// Album art, fetched only for rows on screen, so a list of thousands of liked songs costs no
/// more than a list of ten.
pub(crate) struct Artwork {
    decoder: Option<ImageCache>,
    /// `None` while the image downloads.
    images: HashMap<String, ArtworkEntry>,
    total_bytes: usize,
    /// Requested before the YouTube client was ready. Lists draw from the disk cache before it
    /// is, and they only report visible rows again when those change.
    waiting: Vec<String>,
    decoded: usize,
    queue: VecDeque<String>,
    in_flight: usize,
    last_draw: Cell<Option<Instant>>,
}

impl Default for Artwork {
    fn default() -> Self {
        Self {
            decoder: None,
            images: HashMap::new(),
            total_bytes: 0,
            waiting: Vec::new(),
            decoded: 0,
            queue: VecDeque::new(),
            in_flight: 0,
            last_draw: Cell::new(None),
        }
    }
}

impl Artwork {
    pub(crate) fn get(&self, url: Option<&str>) -> Option<&Image> {
        let entry = self.images.get(url?)?;
        let now = Instant::now();
        entry.last_used.set(now);
        self.last_draw.set(Some(now));
        entry.image.as_ref()
    }

    pub(super) fn set_waker(&mut self, waker: Waker) {
        self.decoder = Some(ImageCache::new(waker));
    }

    /// Returns whether more images finished decoding since the last call.
    pub(super) fn take_newly_decoded(&mut self) -> bool {
        let now = Instant::now();
        self.prune_idle(now);
        self.refresh_weights();
        self.enforce_limits(now);
        let decoded = self.images.values().filter(|entry| entry.image.as_ref().is_some_and(Image::is_ready)).count();
        std::mem::replace(&mut self.decoded, decoded) != decoded
    }

    fn enqueue(&mut self, url: String, now: Instant) {
        if let Some(entry) = self.images.get_mut(&url) {
            entry.last_used.set(now);
            return;
        }
        self.images.insert(url.clone(), ArtworkEntry { image: None, weight: 0, last_used: Cell::new(now) });
        self.queue.push_back(url);
        self.enforce_limits(now);
    }

    fn prune_idle(&mut self, now: Instant) {
        let Some(last_draw) = self.last_draw.get() else { return };
        if now.saturating_duration_since(last_draw) > IDLE_IMAGE_AGE {
            return;
        }
        let mut freed = 0usize;
        self.images.retain(|_, entry| {
            let keep = now.saturating_duration_since(entry.last_used.get()) <= IDLE_IMAGE_AGE;
            if !keep {
                freed = freed.saturating_add(entry.weight);
            }
            keep
        });
        self.total_bytes = self.total_bytes.saturating_sub(freed);
        let images = &self.images;
        self.queue.retain(|url| images.contains_key(url));
    }

    fn refresh_weights(&mut self) {
        let mut total = 0usize;
        for entry in self.images.values_mut() {
            if let Some(image) = &entry.image
                && let Some([width, height]) = image.intrinsic_size()
            {
                let weight = (width as usize).saturating_mul(height as usize).saturating_mul(4).max(1);
                if weight != entry.weight {
                    entry.weight = weight;
                }
            }
            total = total.saturating_add(entry.weight);
        }
        self.total_bytes = total;
    }

    fn enforce_limits(&mut self, now: Instant) {
        while self.images.len() > MAX_IMAGES || self.total_bytes > MAX_BYTES {
            let victim = self
                .images
                .iter()
                .filter(|(_, entry)| now.saturating_duration_since(entry.last_used.get()) > KEEP_VISIBLE_AGE)
                .min_by_key(|(_, entry)| entry.last_used.get())
                .or_else(|| self.images.iter().min_by_key(|(_, entry)| entry.last_used.get()))
                .map(|(url, _)| url.clone());
            let Some(victim) = victim else { break };
            if let Some(entry) = self.images.remove(&victim) {
                self.total_bytes = self.total_bytes.saturating_sub(entry.weight);
            }
            self.queue.retain(|queued| queued != &victim);
        }
    }
}

impl State {
    pub(crate) fn rows_visible(&mut self, list: TrackList, rows: Range<usize>) {
        let covers = match list {
            TrackList::Browse => self.browse.covers(rows),
            TrackList::Queue => slice_covers(&self.playback.queue, rows),
            TrackList::Collection => match &self.nav.page {
                super::Page::Collection(collection) => slice_covers(self.collections.tracks(&collection.id), rows),
                _ => Vec::new(),
            },
        };
        self.fetch_artwork(covers);
    }

    pub(super) fn fetch_artwork(&mut self, urls: Vec<String>) {
        if self.client().is_none() {
            for url in urls {
                if self.artwork.waiting.len() >= MAX_WAITING {
                    break;
                }
                if !self.artwork.waiting.contains(&url) {
                    self.artwork.waiting.push(url);
                }
            }
            return;
        }
        let now = Instant::now();
        for url in urls {
            self.artwork.enqueue(url, now);
        }
        self.pump_artwork_fetches();
    }

    fn pump_artwork_fetches(&mut self) {
        let Some(client) = self.client() else { return };
        while self.artwork.in_flight < MAX_FETCHES {
            let Some(url) = self.artwork.queue.pop_front() else { break };
            if !self.artwork.images.contains_key(&url) {
                continue;
            }
            self.artwork.in_flight += 1;
            let (client, handle) = (Arc::clone(&client), self.handle.clone());
            spawn("ytm-artwork", move || {
                let fetched = client.artwork().fetch(&url);
                handle.update(move |s, _| s.finish_artwork_fetch(url, fetched));
            });
        }
    }

    fn finish_artwork_fetch(&mut self, url: String, fetched: ytm_core::Result<Vec<u8>>) {
        self.artwork.in_flight = self.artwork.in_flight.saturating_sub(1);
        let now = Instant::now();
        let loaded = match (fetched, self.artwork.decoder.as_ref()) {
            (Ok(bytes), Some(decoder)) => {
                let encoded = bytes.len();
                Some((decoder.load(bytes), encoded))
            }
            _ => None,
        };
        if let Some((image, encoded)) = loaded {
            if let Some(entry) = self.artwork.images.get_mut(&url) {
                let weight = encoded.saturating_mul(4).max(16 * 1024);
                self.artwork.total_bytes = self.artwork.total_bytes.saturating_sub(entry.weight).saturating_add(weight);
                entry.weight = weight;
                entry.image = Some(image);
                entry.last_used.set(now);
            }
        } else if self.artwork.images.get(&url).is_some_and(|entry| entry.image.is_none()) {
            self.artwork.images.remove(&url);
        }
        self.artwork.enforce_limits(now);
        self.pump_artwork_fetches();
    }

    /// Fetches the covers that lists asked for before the client was ready.
    pub(super) fn fetch_waiting_artwork(&mut self) {
        let waiting = std::mem::take(&mut self.artwork.waiting);
        self.fetch_artwork(waiting);
    }
}

fn slice_covers(tracks: &[ytm_core::Track], rows: Range<usize>) -> Vec<String> {
    let rows = rows.start.min(tracks.len())..rows.end.min(tracks.len());
    tracks[rows].iter().filter_map(|track| track.cover.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn insert(art: &mut Artwork, url: &str, weight: usize, at: Instant) {
        art.total_bytes = art.total_bytes.saturating_add(weight);
        art.images.insert(url.to_owned(), ArtworkEntry { image: None, weight, last_used: Cell::new(at) });
    }

    #[test]
    fn loading_two_thousand_covers_keeps_images_and_queue_bounded() {
        let mut art = Artwork::default();
        let start = Instant::now();
        for i in 0..2_000 {
            art.enqueue(format!("https://cover.example/{i}"), start + Duration::from_micros(i as u64));
        }
        assert_eq!(art.images.len(), MAX_IMAGES);
        assert!(art.queue.len() <= MAX_IMAGES);
        assert!(art.images.contains_key("https://cover.example/1999"));
        assert!(!art.images.contains_key("https://cover.example/0"));
    }

    #[test]
    fn lru_evicts_oldest_and_respects_byte_cap() {
        let base = Instant::now();
        let mut art = Artwork::default();
        for i in 0..MAX_IMAGES {
            insert(&mut art, &format!("u{i}"), 0, base + Duration::from_millis(i as u64));
        }
        let later = base + Duration::from_secs(30);
        insert(&mut art, "fresh", 0, later);
        art.enforce_limits(later);
        assert_eq!(art.images.len(), MAX_IMAGES);
        assert!(!art.images.contains_key("u0"));
        assert!(art.images.contains_key("fresh"));

        let mut heavy = Artwork::default();
        for i in 0..100 {
            insert(&mut heavy, &format!("h{i}"), 1024 * 1024, base + Duration::from_secs(i as u64));
        }
        heavy.enforce_limits(base + Duration::from_secs(200));
        assert!(heavy.total_bytes <= MAX_BYTES);
        assert!(heavy.images.len() < 100);
        assert!(!heavy.images.contains_key("h0"));
    }

    #[test]
    fn keep_recently_visible_images_over_older_ones() {
        let now = Instant::now();
        let mut art = Artwork::default();
        insert(&mut art, "visible", 0, now - Duration::from_secs(1));
        for i in 0..MAX_IMAGES {
            insert(&mut art, &format!("old{i}"), 0, now - Duration::from_secs(120 + i as u64));
        }
        art.enforce_limits(now);
        assert!(art.images.contains_key("visible"));
        assert!(art.images.len() <= MAX_IMAGES);
    }

    #[test]
    fn drops_images_idle_while_browsing_but_keeps_them_when_at_rest() {
        let now = Instant::now();
        let mut art = Artwork::default();
        insert(&mut art, "stale", 0, now - Duration::from_secs(120));
        art.last_draw.set(Some(now - Duration::from_secs(1)));
        art.prune_idle(now);
        assert!(!art.images.contains_key("stale"));

        let mut resting = Artwork::default();
        insert(&mut resting, "on-screen", 0, now - Duration::from_secs(120));
        resting.last_draw.set(Some(now - Duration::from_secs(300)));
        resting.prune_idle(now);
        assert!(resting.images.contains_key("on-screen"));
    }
}
