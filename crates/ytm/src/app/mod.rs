//! Application state and the actions that change it.
//!
//! Each submodule owns one part of [`State`] and the `impl State` methods that drive it. Slow
//! work runs on Rune's task pool through [`spawn`] and lands back on the UI thread through
//! `AppHandle::update`, so handlers never block a frame.

mod account;
mod artwork;
mod browse;
mod keys;
mod media;
mod playback;
mod prefetch;
mod scenes;

use std::sync::Arc;

use rune::{AppHandle, Tx, Waker};
use ytm_core::{Client, MediaControls, Player};

pub(crate) use account::Account;
pub(crate) use artwork::Artwork;
pub(crate) use browse::{Browse, LibraryTab, TrackList};
pub(crate) use keys::on_key;
pub(crate) use playback::Playback;
pub(crate) use prefetch::{HOVER_DELAY, Prefetch};
pub(crate) use scenes::SCENES;

pub(crate) struct State {
    handle: AppHandle<State>,
    /// `None` until the services open after the first frame.
    services: Option<Services>,
    pub(crate) browse: Browse,
    pub(crate) playback: Playback,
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
            browse: Browse::default(),
            playback: Playback::default(),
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
            let opened = Client::open().and_then(|client| Ok((client, Player::new(events)?)));
            let media = MediaControls::new(media_commands)
                .inspect_err(|err| eprintln!("ytm: media keys are off: {err}"))
                .ok()
                .map(Arc::new);
            handle.update(move |s, _| match opened {
                Ok((client, player)) => {
                    s.account.signed_in = client.is_signed_in();
                    s.services = Some(Services { client: Arc::new(client), player, media });
                    s.show_library(if s.account.signed_in { LibraryTab::Liked } else { LibraryTab::Recent });
                    s.warm_up_streams();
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

pub(crate) fn setup(s: &mut State, waker: Waker) {
    s.browse.set_waker(waker.clone());
    s.artwork.set_waker(waker);
}

/// Runs when a waker fires. Returns whether anything on screen changed.
pub(crate) fn poll(s: &mut State, _: f64, _: &mut Tx) -> bool {
    let searched = s.take_search_results();
    let art_loaded = s.artwork.take_newly_decoded();
    searched || art_loaded
}
