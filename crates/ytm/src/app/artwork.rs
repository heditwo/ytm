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
        let covers = self.browse.covers(list, rows, &self.playback.queue);
        self.fetch_artwork(covers);
    }

    pub(super) fn fetch_artwork(&mut self, urls: Vec<String>) {
        let Some(client) = self.client() else { return };
        for url in urls {
            if self.artwork.images.contains_key(&url) {
                continue;
            }
            self.artwork.images.insert(url.clone(), None);
            let (client, handle) = (Arc::clone(&client), self.handle.clone());
            spawn("ytm-artwork", move || {
                let Ok(bytes) = client.artwork().fetch(&url) else { return };
                handle.update(move |s, _| {
                    if let Some(decoder) = &s.artwork.decoder {
                        s.artwork.images.insert(url, Some(decoder.load(bytes)));
                    }
                });
            });
        }
    }
}
