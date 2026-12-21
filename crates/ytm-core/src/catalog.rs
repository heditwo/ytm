use rustypipe::client::RustyPipe;
use tokio::runtime::Handle;

use crate::{Result, Track};

/// The most liked songs to load. YouTube pages them 100 at a time.
const LIKED_LIMIT: usize = 10_000;

/// Searching and browsing YouTube Music.
pub struct Catalog {
    rt: Handle,
    rp: RustyPipe,
}

impl Catalog {
    pub(crate) fn new(rt: Handle, rp: RustyPipe) -> Self {
        Self { rt, rp }
    }

    pub fn search(&self, query: &str) -> Result<Vec<Track>> {
        let found = self.rt.block_on(self.rp.query().music_search_tracks(query))?;
        Ok(found.items.items.into_iter().map(Track::from).collect())
    }

    /// The radio YouTube Music starts when you play a single track: the track, then similar ones.
    pub fn radio(&self, track_id: &str) -> Result<Vec<Track>> {
        let radio = self.rt.block_on(self.rp.query().music_radio_track(track_id))?;
        Ok(radio.items.into_iter().map(Track::from).collect())
    }

    /// The signed-in user's liked songs, newest first, calling `on_page` as each page arrives.
    pub fn liked_pages(&self, mut on_page: impl FnMut(&[Track])) -> Result<()> {
        let mut paginator = self.rt.block_on(self.rp.query().music_liked_tracks())?.tracks;
        let mut loaded = 0;
        loop {
            let remaining = LIKED_LIMIT.saturating_sub(loaded);
            let mut items = std::mem::take(&mut paginator.items);
            items.truncate(remaining);
            loaded += items.len();
            if !items.is_empty() {
                let page: Vec<Track> = items.into_iter().map(Track::from).collect();
                on_page(&page);
            }
            if loaded >= LIKED_LIMIT {
                break;
            }
            let Some(next) = self.rt.block_on(paginator.next(self.rp.query()))? else { break };
            paginator = next;
        }
        Ok(())
    }

    /// The signed-in user's liked songs, newest first.
    pub fn liked(&self) -> Result<Vec<Track>> {
        let mut tracks = Vec::new();
        self.liked_pages(|page| tracks.extend_from_slice(page))?;
        Ok(tracks)
    }
}
