//! Application state and the actions that change it.
//!
//! Each submodule owns one part of [`State`] and the `impl State` methods that drive it. Slow
//! work runs on Rune's task pool through [`spawn`] and lands back on the UI thread through
//! `AppHandle::update`, so handlers never block a frame.

mod account;
mod artist;
mod artwork;
mod browse;
mod collections;
mod explore;
mod handoff;
mod home;
mod keys;
mod library_edit;
mod lyrics;
mod media;
mod menu;
mod nav;
mod playback;
mod prefetch;
mod queue;
mod scenes;
mod search;
pub(crate) mod volume;

use std::collections::HashMap;
use std::sync::Arc;

use rune::{AppHandle, Tx, Waker};
use ytm_core::{Client, MediaControls, Player};

pub(crate) use account::Account;
pub(crate) use artist::ArtistState;
pub(crate) use artwork::Artwork;
pub(crate) use browse::{Browse, LibraryTab, TrackList};
pub(crate) use collections::Collections;
pub(crate) use explore::Explore;
pub(crate) use handoff::Handoff;
pub(crate) use home::Home;
pub(crate) use keys::on_key;
pub(crate) use library_edit::{LibraryUi, PlaylistDialog};
pub(crate) use lyrics::{LyricsUi, RightTab};
pub(crate) use menu::{MenuState, TrackOrigin};
pub(crate) use nav::{Nav, Page};
pub(crate) use playback::Playback;
pub(crate) use prefetch::{HOVER_DELAY, Prefetch};
pub(crate) use queue::{QueueUi, row_id as queue_row_id};
pub(crate) use scenes::SCENES;
pub(crate) use search::Search;

pub(crate) struct State {
    handle: AppHandle<State>,
    /// `None` until the services open after the first frame.
    services: Option<Services>,
    pub(crate) nav: Nav,
    pub(crate) browse: Browse,
    pub(crate) home: Home,
    pub(crate) explore: Explore,
    pub(crate) lyrics: LyricsUi,
    pub(crate) artist: ArtistState,
    pub(crate) search: Search,
    pub(crate) collections: Collections,
    pub(crate) playback: Playback,
    pub(crate) queue_ui: QueueUi,
    pub(crate) menu: MenuState,
    pub(crate) library: LibraryUi,
    pub(crate) handoff: Handoff,
    pub(crate) account: Account,
    pub(crate) artwork: Artwork,
    pub(crate) prefetch: Prefetch,
    /// The last failure, shown in the header until the next action clears it.
    pub(crate) error: Option<String>,
}

#[derive(Clone)]
struct Services {
    client: Arc<Client>,
    player: Player,
    /// `None` when the system has no media controls service, such as no D-Bus session.
    media: Option<Arc<MediaControls>>,
}

impl State {
    pub(crate) fn new(handle: AppHandle<State>) -> Self {
        Self {
            handle,
            services: None,
            nav: Nav::default(),
            browse: Browse::default(),
            home: Home::default(),
            explore: Explore::default(),
            lyrics: LyricsUi::default(),
            artist: ArtistState::default(),
            search: Search::default(),
            collections: Collections::default(),
            playback: Playback::default(),
            queue_ui: QueueUi::default(),
            menu: MenuState::default(),
            library: LibraryUi::default(),
            handoff: Handoff::default(),
            account: Account::default(),
            artwork: Artwork::default(),
            prefetch: Prefetch::default(),
            error: None,
        }
    }

    pub(crate) fn is_ready(&self) -> bool {
        self.services.is_some()
    }

    fn client(&self) -> Option<Arc<Client>> {
        self.services.as_ref().map(|s| Arc::clone(&s.client))
    }

    fn player(&self) -> Option<&Player> {
        self.services.as_ref().map(|s| &s.player)
    }

    fn media(&self) -> Option<&MediaControls> {
        self.services.as_ref()?.media.as_deref()
    }

    /// Opens the database, the YouTube client and mpv after the first frame, so the window
    /// shows at once.
    pub(crate) fn start(&mut self) {
        let handle = self.handle.clone();
        let events = self.player_events();
        let media_commands = self.media_commands();
        spawn("ytm-start", move || {
            let opened = Client::open().and_then(|client| {
                let discover = client.discover();
                let cached_home = discover.cached_home();
                let signed_in = client.is_signed_in();
                let cached_saved = if signed_in { discover.cached_saved_collections() } else { None };
                let cached_explore = client.explore().cached_explore();
                let player = Player::new(events)?;
                let liked = if signed_in {
                    client.library().liked().unwrap_or_else(|err| {
                        eprintln!("ytm: could not load liked songs: {err}");
                        Vec::new()
                    })
                } else {
                    Vec::new()
                };
                Ok((client, player, liked, cached_home, cached_saved, cached_explore))
            });
            let media = MediaControls::new(media_commands)
                .inspect_err(|err| eprintln!("ytm: media keys are off: {err}"))
                .ok()
                .map(Arc::new);
            handle.update(move |s, _| match opened {
                Ok((client, player, liked, cached_home, cached_saved, cached_explore)) => {
                    s.account.signed_in = client.is_signed_in();
                    s.services = Some(Services { client: Arc::new(client), player, media });
                    s.fetch_waiting_artwork();
                    s.apply_volume_settings();
                    s.set_liked_tracks(&liked);
                    s.browse.set_liked_cache(liked);
                    if let Some(shelves) = cached_home {
                        s.home.set_cached(shelves);
                    }
                    if let Some(saved) = cached_saved {
                        s.collections.set_cached_saved(saved);
                    }
                    if let Some(page) = cached_explore {
                        s.explore.set_cached(page);
                    }
                    s.warm_up_streams();
                    s.enter_current_page();
                    s.start_handoff_timer();
                    s.check_handoff();
                }
                Err(err) => s.error = Some(format!("Could not start: {err}")),
            });
        });
    }
}

impl State {
    /// Readies YouTube's challenge solver before the first click, so that click plays at once.
    fn warm_up_streams(&self) {
        let Some(client) = self.client() else { return };
        spawn("ytm-warm-up", move || {
            if let Err(err) = client.streams().warm_up() {
                eprintln!("ytm: stream warm-up failed: {err}");
            }
        });
    }
}

/// Runs blocking work on Rune's task pool.
fn spawn(name: &'static str, work: impl FnOnce() + Send + 'static) {
    if let Err(err) = rune::task::spawn(name, work) {
        eprintln!("ytm: could not start {name}: {err}");
    }
}

/// Stable row keys for a list of tracks: repeats get an occurrence suffix computed once when the
/// list is set, not on every frame.
pub(crate) fn unique_keys<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut counts: HashMap<&'a str, usize> = HashMap::new();
    ids.into_iter()
        .map(|id| {
            let count = counts.entry(id).or_insert(0);
            *count += 1;
            if *count == 1 { id.to_owned() } else { format!("{id}#{count}") }
        })
        .collect()
}

pub(crate) fn setup(s: &mut State, waker: Waker) {
    s.browse.set_waker(waker.clone());
    s.search.set_waker(waker.clone());
    s.artwork.set_waker(waker);
    s.start_lyrics_ticker();
}

/// Runs when a waker fires. Returns whether anything on screen changed.
pub(crate) fn poll(s: &mut State, _: f64, _: &mut Tx) -> bool {
    let searched = s.take_search_results();
    let art_loaded = s.artwork.take_newly_decoded();
    let played = s.sync_played();
    let lyrics = s.sync_lyrics();
    searched || art_loaded || played || lyrics
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unique_keys_keep_first_occurrence_and_number_repeats() {
        let keys = unique_keys(["a", "b", "a", "c", "a", "b"]);
        assert_eq!(keys, ["a", "b", "a#2", "c", "a#3", "b#2"]);
    }
}
