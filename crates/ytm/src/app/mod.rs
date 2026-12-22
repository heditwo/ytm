//! Application state; blocking work runs on Rune's task pool via `spawn`.

mod account;
mod artist;
mod artwork;
mod browse;
mod collections;
mod discord;
mod downloads;
mod explore;
mod handoff;
mod home;
mod keys;
mod library_edit;
mod library_page;
mod lyrics;
mod media;
mod menu;
mod nav;
mod playback;
mod prefetch;
mod queue;
mod scenes;
mod search;
mod settings_page;
mod sleep_timer;
mod update;
pub(crate) mod volume;

use std::collections::HashMap;
use std::sync::Arc;

use rune::{AppHandle, Tx, Waker};
use ytm_core::{Client, DiscordPresence, MediaControls, Player};

pub(crate) use account::Account;
pub(crate) use artist::ArtistState;
pub(crate) use artwork::Artwork;
pub(crate) use browse::{Browse, LibraryTab, TrackList};
pub(crate) use collections::Collections;
pub(crate) use downloads::DownloadsUi;
pub(crate) use explore::Explore;
pub(crate) use handoff::Handoff;
pub(crate) use home::Home;
pub(crate) use keys::on_key;
pub(crate) use library_edit::{LibraryUi, PlaylistDialog};
pub(crate) use library_page::{LibraryPage, LibrarySection, LibrarySort};
pub(crate) use lyrics::{LyricsUi, RightTab};
pub(crate) use menu::{MenuState, TrackOrigin};
pub(crate) use nav::{Nav, Page};
pub(crate) use playback::Playback;
pub(crate) use prefetch::{HOVER_DELAY, Prefetch};
pub(crate) use queue::{QueueUi, row_id as queue_row_id};
pub(crate) use scenes::SCENES;
pub(crate) use search::Search;
pub(crate) use settings_page::SettingsUi;
pub(crate) use sleep_timer::{SleepMode, SleepUi};
pub(crate) use update::{Release, UpdateState, UpdatesUi};

pub(crate) struct State {
    handle: AppHandle<State>,
    /// Opened after the first frame.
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
    pub(crate) library_page: LibraryPage,
    pub(crate) handoff: Handoff,
    pub(crate) account: Account,
    pub(crate) artwork: Artwork,
    pub(crate) prefetch: Prefetch,
    pub(crate) settings_page: SettingsUi,
    pub(crate) sleep: SleepUi,
    pub(crate) downloads: DownloadsUi,
    pub(crate) updates: UpdatesUi,
    pub(crate) offline: bool,
    /// Shown in the header until cleared.
    pub(crate) error: Option<String>,
}

#[derive(Clone)]
struct Services {
    client: Arc<Client>,
    player: Player,
    /// `None` when the system has no media service.
    media: Option<Arc<MediaControls>>,
    discord: Arc<DiscordPresence>,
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
            library_page: LibraryPage::default(),
            handoff: Handoff::default(),
            account: Account::default(),
            artwork: Artwork::default(),
            prefetch: Prefetch::default(),
            settings_page: SettingsUi::default(),
            sleep: SleepUi::default(),
            downloads: DownloadsUi::default(),
            updates: UpdatesUi::default(),
            offline: false,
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

    fn discord(&self) -> Option<&DiscordPresence> {
        Some(self.services.as_ref()?.discord.as_ref())
    }

    /// Starts services after the first frame.
    pub(crate) fn start(&mut self) {
        let handle = self.handle.clone();
        let events = self.player_events();
        let media_commands = self.media_commands();
        let discord = Arc::new(DiscordPresence::start());
        spawn("ytm-start", move || {
            let opened = Client::open().and_then(|client| {
                let discover = client.discover();
                let cached_home = discover.cached_home();
                let signed_in = client.is_signed_in();
                let cached_saved = if signed_in { discover.cached_saved_collections() } else { None };
                let cached_explore = client.explore().cached_explore();
                let cached_library = if signed_in { client.user_library().cached() } else { None };
                let player = Player::new(events)?;
                let liked = if signed_in {
                    client.library().liked().unwrap_or_else(|err| {
                        eprintln!("ytm: couldn't load liked songs: {err}");
                        Vec::new()
                    })
                } else {
                    Vec::new()
                };
                Ok((client, player, liked, cached_home, cached_saved, cached_explore, cached_library))
            });
            let media = MediaControls::new(media_commands)
                .inspect_err(|err| eprintln!("ytm: couldn't start media keys: {err}"))
                .ok()
                .map(Arc::new);
            handle.update(move |s, tx| match opened {
                Ok((client, player, liked, cached_home, cached_saved, cached_explore, cached_library)) => {
                    s.account.signed_in = client.is_signed_in();
                    s.services = Some(Services { client: Arc::new(client), player, media, discord });
                    s.fetch_waiting_artwork();
                    s.load_downloads();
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
                    if let Some(data) = cached_library {
                        s.library_page.set_cached(data);
                    }
                    s.warm_up_streams();
                    s.enter_current_page();
                    s.check_handoff();
                    s.start_updates(tx);
                }
                Err(err) => s.error = Some(format!("Couldn't start: {err}")),
            });
        });
    }
}

impl State {
    /// Warms up streams so the first click plays at once.
    fn warm_up_streams(&self) {
        let Some(client) = self.client() else { return };
        spawn("ytm-warm-up", move || {
            if let Err(err) = client.streams().warm_up() {
                eprintln!("ytm: couldn't warm up streams: {err}");
            }
        });
    }
}

fn spawn(name: &'static str, work: impl FnOnce() + Send + 'static) {
    if let Err(err) = rune::task::spawn(name, work) {
        eprintln!("ytm: couldn't start {name}: {err}");
    }
}

/// Stable row keys for repeated tracks.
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
    s.start_sleep_ticker();
}

/// Runs when a waker fires; true if the screen changed.
pub(crate) fn poll(s: &mut State, _: f64, tx: &mut Tx) -> bool {
    s.schedule_handoff(tx);
    let searched = s.take_search_results();
    let art_loaded = s.artwork.take_newly_decoded();
    let played = s.sync_played();
    let lyrics = s.poll_lyrics(tx);
    let updates = s.poll_updates(tx);
    searched || art_loaded || played || lyrics || updates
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
