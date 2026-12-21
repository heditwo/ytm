use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use rune::{Image, ImageCache, Waker};

use super::{State, TrackList, spawn};

/// Album art, fetched only for rows on screen, so a list of thousands of liked songs costs no
/// more than a list of ten.
#[derive(Default)]
pub(crate) struct Artwork {
    decoder: Option<ImageCache>,
    /// `None` while the image downloads.
    images: HashMap<String, Option<Image>>,
    /// Requested before the YouTube client was ready. Lists draw from the disk cache before it
    /// is, and they only report visible rows again when those change.
    waiting: Vec<String>,
    decoded: usize,
}

impl Artwork {
    pub(crate) fn get(&self, url: Option<&str>) -> Option<&Image> {
        self.images.get(url?)?.as_ref()
    }

    pub(super) fn set_waker(&mut self, waker: Waker) {
        self.decoder = Some(ImageCache::new(waker));
    }

    /// Returns whether more images finished decoding since the last call.
    pub(super) fn take_newly_decoded(&mut self) -> bool {
        let decoded = self.images.values().flatten().filter(|image| image.is_ready()).count();
        std::mem::replace(&mut self.decoded, decoded) != decoded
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
        let Some(client) = self.client() else {
            self.artwork.waiting.extend(urls);
            return;
        };
        for url in urls {
            if self.artwork.images.contains_key(&url) {
                continue;
            }
            self.artwork.images.insert(url.clone(), None);
            let (client, handle) = (Arc::clone(&client), self.handle.clone());
            spawn("ytm-artwork", move || {
                let fetched = client.artwork().fetch(&url);
                handle.update(move |s, _| match (fetched, &s.artwork.decoder) {
                    (Ok(bytes), Some(decoder)) => {
                        s.artwork.images.insert(url, Some(decoder.load(bytes)));
                    }
                    // Forget the attempt, so the cover is asked for again when it is next on screen.
                    _ => {
                        s.artwork.images.remove(&url);
                    }
                });
            });
        }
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
