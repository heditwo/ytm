//! Likes, playlist dialogs and playlist edits, with toasts for each outcome.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use rune::TextEdit;
use ytm_core::{Collection, CollectionKind, Rating, Track};

use super::{LibraryTab, Page, State, spawn};

pub(crate) enum PlaylistDialog {
    New { name: TextEdit, track: Option<Track> },
    Rename { id: String, title: String, name: TextEdit },
    Delete { id: String, title: String },
}

impl PlaylistDialog {
    pub(crate) fn text_mut(&mut self) -> Option<&mut TextEdit> {
        match self {
            Self::New { name, .. } | Self::Rename { name, .. } => Some(name),
            Self::Delete { .. } => None,
        }
    }
}

pub(crate) struct ToastState {
    pub(crate) message: String,
    pub(crate) detail: Option<String>,
    pub(crate) error: bool,
    pub(crate) generation: u64,
}

#[derive(Default)]
pub(crate) struct LibraryUi {
    pub(crate) liked: HashSet<String>,
    liked_tracks: Vec<Track>,
    pub(crate) disliked: HashSet<String>,
    pub(crate) dialog: Option<PlaylistDialog>,
    pub(crate) toast: Option<ToastState>,
    generation: u64,
}

impl State {
    pub(crate) fn set_liked_tracks(&mut self, tracks: &[Track]) {
        self.library.liked = tracks.iter().map(|track| track.id.clone()).collect();
        self.library.liked_tracks = tracks.to_vec();
    }

    pub(crate) fn is_liked(&self, video_id: &str) -> bool {
        self.account.signed_in && self.library.liked.contains(video_id)
    }

    pub(crate) fn is_disliked(&self, video_id: &str) -> bool {
        self.account.signed_in && self.library.disliked.contains(video_id)
    }

    #[allow(dead_code)]
    pub(crate) fn is_current_liked(&self) -> bool {
        self.playback.now_playing().is_some_and(|track| self.is_liked(&track.id))
    }

    /// Toggles the like state of the track in the player bar.
    #[allow(dead_code)]
    pub(crate) fn toggle_like_current(&mut self) {
        if let Some(track) = self.playback.now_playing().cloned() {
            self.toggle_like(&track);
        }
    }

    #[allow(dead_code)]
    pub(crate) fn toggle_like(&mut self, track: &Track) {
        if self.is_liked(&track.id) {
            self.remove_like(track);
        } else {
            self.like(track);
        }
    }

    pub(crate) fn like(&mut self, track: &Track) {
        self.rate_track(track, Rating::Like);
    }

    pub(crate) fn dislike(&mut self, track: &Track) {
        self.rate_track(track, Rating::Dislike);
    }

    pub(crate) fn remove_like(&mut self, track: &Track) {
        self.rate_track(track, Rating::None);
    }

    fn rate_track(&mut self, track: &Track, rating: Rating) {
        if !self.account.signed_in {
            self.show_error_toast("Sign in to like songs", None);
            return;
        }
        let Some(client) = self.client() else { return };
        let id = track.id.clone();
        let title = track.title.clone();
        let rated_track = track.clone();
        let expected_liked = rating == Rating::Like;
        let handle = self.handle.clone();
        spawn("ytm-rate", move || {
            let result = match rating {
                Rating::Like => client.library_edit().like(&id),
                Rating::Dislike => client.library_edit().dislike(&id),
                Rating::None => client.library_edit().remove_like(&id),
            }
            .map_err(|err| err.to_string());
            handle.update(move |s, _| match result {
                Ok(()) => {
                    match rating {
                        Rating::Like => {
                            s.library.liked.insert(id.clone());
                            s.library.disliked.remove(&id);
                            if !s.library.liked_tracks.iter().any(|track| track.id == id) {
                                s.library.liked_tracks.insert(0, rated_track);
                            }
                            s.show_toast("Added to liked songs");
                        }
                        Rating::Dislike => {
                            s.library.liked.remove(&id);
                            s.library.liked_tracks.retain(|track| track.id != id);
                            s.library.disliked.insert(id.clone());
                            s.show_toast(format!("Disliked “{title}”"));
                        }
                        Rating::None => {
                            s.library.liked.remove(&id);
                            s.library.liked_tracks.retain(|track| track.id != id);
                            s.library.disliked.remove(&id);
                            s.show_toast("Removed from liked songs");
                        }
                    }
                    let local = s.library.liked_tracks.clone();
                    s.browse.set_liked_cache(local);
                    s.refresh_liked_until(id, expected_liked);
                }
                Err(err) => s.show_error_toast("Could not update your liked songs", Some(err)),
            });
        });
    }

    /// Refreshes the liked list and cache. YouTube's liked list can take a few seconds to
    /// reflect a new rating, so wait for `video_id` to reach `expected_liked` before replacing the
    /// local list.
    fn refresh_liked_until(&mut self, video_id: String, expected_liked: bool) {
        if !self.account.signed_in {
            return;
        }
        let Some(client) = self.client() else { return };
        let handle = self.handle.clone();
        spawn("ytm-liked-refresh", move || {
            let deadline = Instant::now() + Duration::from_secs(10);
            let result = loop {
                match client.catalog().liked() {
                    Ok(tracks) => {
                        let matched = tracks.iter().any(|track| track.id == video_id) == expected_liked;
                        if matched || Instant::now() >= deadline {
                            break Ok(tracks);
                        }
                    }
                    Err(err) => break Err(err.to_string()),
                }
                std::thread::sleep(Duration::from_millis(400));
            };
            let result = match result {
                Ok(tracks) => {
                    if let Err(err) = client.library().save_liked(&tracks) {
                        eprintln!("ytm: could not save liked songs: {err}");
                    }
                    Ok(tracks)
                }
                Err(err) => Err(err),
            };
            handle.update(move |s, _| match result {
                Ok(tracks) => {
                    s.set_liked_tracks(&tracks);
                    s.browse.set_liked_cache(tracks);
                }
                Err(err) => s.show_error_toast("Could not refresh liked songs", Some(err)),
            });
        });
    }

    pub(crate) fn refresh_liked_cache(&mut self) {
        if !self.account.signed_in {
            return;
        }
        let Some(client) = self.client() else { return };
        let handle = self.handle.clone();
        spawn("ytm-liked-refresh", move || {
            let result = client.catalog().liked();
            let result = match result {
                Ok(tracks) => {
                    if let Err(err) = client.library().save_liked(&tracks) {
                        eprintln!("ytm: could not save liked songs: {err}");
                    }
                    Ok(tracks)
                }
                Err(err) => Err(err.to_string()),
            };
            handle.update(move |s, _| match result {
                Ok(tracks) => {
                    s.set_liked_tracks(&tracks);
                    s.browse.set_liked_cache(tracks);
                }
                Err(err) => s.show_error_toast("Could not refresh liked songs", Some(err)),
            });
        });
    }

    pub(crate) fn clear_liked_state(&mut self) {
        self.library.liked.clear();
        self.library.liked_tracks.clear();
        self.library.disliked.clear();
    }

    /// Re-reads playlists and the open collection after YouTube has had a moment to apply an edit.
    fn refresh_after_edit(&self, open_collection: Option<String>) {
        let handle = self.handle.clone();
        let _ = rune::task::spawn_after("ytm-edit-refresh", Duration::from_millis(900), move || {
            handle.update(move |s, _| {
                s.refresh_saved_collections_now();
                if let Some(id) = open_collection {
                    s.reload_open_collection(&id);
                }
            });
        });
        let handle = self.handle.clone();
        let _ = rune::task::spawn_after("ytm-edit-refresh-late", Duration::from_millis(2000), move || {
            handle.update(|s, _| s.refresh_saved_collections_now());
        });
    }

    pub(crate) fn open_new_playlist_dialog(&mut self, track: Option<Track>) {
        if !self.account.signed_in {
            self.show_error_toast("Sign in to create playlists", None);
            return;
        }
        self.library.dialog = Some(PlaylistDialog::New { name: TextEdit::new(""), track });
    }

    pub(crate) fn open_rename_playlist_dialog(&mut self, id: &str, title: &str) {
        if !self.account.signed_in {
            self.show_error_toast("Sign in to rename playlists", None);
            return;
        }
        self.library.dialog =
            Some(PlaylistDialog::Rename { id: id.to_owned(), title: title.to_owned(), name: TextEdit::new(title) });
    }

    pub(crate) fn open_delete_playlist_dialog(&mut self, id: &str, title: &str) {
        if !self.account.signed_in {
            self.show_error_toast("Sign in to delete playlists", None);
            return;
        }
        self.library.dialog = Some(PlaylistDialog::Delete { id: id.to_owned(), title: title.to_owned() });
    }

    pub(crate) fn close_dialog(&mut self) {
        self.library.dialog = None;
    }

    pub(crate) fn confirm_dialog(&mut self) {
        let Some(dialog) = self.library.dialog.take() else { return };
        match dialog {
            PlaylistDialog::New { name, track } => {
                let title = name.text.trim().to_owned();
                if title.is_empty() {
                    self.library.dialog = Some(PlaylistDialog::New { name, track });
                    self.show_error_toast("Playlist name cannot be empty", None);
                    return;
                }
                if !valid_playlist_title(&title) {
                    self.library.dialog = Some(PlaylistDialog::New { name, track });
                    self.show_error_toast("Playlist name cannot contain < or >", None);
                    return;
                }
                self.create_playlist(title, track);
            }
            PlaylistDialog::Rename { id, title, name } => {
                let new_title = name.text.trim().to_owned();
                if new_title.is_empty() {
                    self.library.dialog = Some(PlaylistDialog::Rename { id, title, name });
                    self.show_error_toast("Playlist name cannot be empty", None);
                    return;
                }
                if !valid_playlist_title(&new_title) {
                    self.library.dialog = Some(PlaylistDialog::Rename { id, title, name });
                    self.show_error_toast("Playlist name cannot contain < or >", None);
                    return;
                }
                self.rename_playlist(id, title, new_title);
            }
            PlaylistDialog::Delete { id, title } => self.delete_playlist(id, title),
        }
    }

    fn create_playlist(&mut self, title: String, track: Option<Track>) {
        let Some(client) = self.client() else { return };
        let video_ids: Vec<String> = track.iter().map(|track| track.id.clone()).collect();
        let created_title = title.clone();
        let handle = self.handle.clone();
        spawn("ytm-create-playlist", move || {
            let result =
                client.library_edit().create_playlist(&title, "PRIVATE", &video_ids).map_err(|err| err.to_string());
            let had_track = !video_ids.is_empty();
            handle.update(move |s, _| match result {
                Ok(id) => {
                    s.show_toast(format!("Created playlist “{created_title}”"));
                    if !had_track {
                        s.open_collection(Collection {
                            id,
                            kind: CollectionKind::Playlist,
                            title: created_title,
                            subtitle: String::new(),
                            cover: None,
                        });
                    }
                    s.refresh_after_edit(None);
                }
                Err(err) => s.show_error_toast("Could not create playlist", Some(err)),
            });
        });
    }

    fn rename_playlist(&mut self, id: String, old_title: String, title: String) {
        let Some(client) = self.client() else { return };
        let handle = self.handle.clone();
        let new_title = title.clone();
        spawn("ytm-rename-playlist", move || {
            let result = client.library_edit().rename_playlist(&id, &title).map_err(|err| err.to_string());
            handle.update(move |s, _| match result {
                Ok(()) => {
                    s.apply_playlist_title(&id, &new_title);
                    s.show_toast(format!("Renamed “{old_title}” to “{new_title}”"));
                    s.refresh_after_edit(None);
                }
                Err(err) => s.show_error_toast("Could not rename playlist", Some(err)),
            });
        });
    }

    fn delete_playlist(&mut self, id: String, title: String) {
        let Some(client) = self.client() else { return };
        let handle = self.handle.clone();
        spawn("ytm-delete-playlist", move || {
            let result = client.library_edit().delete_playlist(&id).map_err(|err| err.to_string());
            handle.update(move |s, _| match result {
                Ok(()) => {
                    s.collections.forget(&id);
                    if matches!(&s.nav.page, Page::Collection(collection) if collection.id == id) {
                        s.leave_deleted_collection(&id);
                    }
                    s.show_toast(format!("Deleted playlist “{title}”"));
                    s.refresh_after_edit(None);
                }
                Err(err) => s.show_error_toast("Could not delete playlist", Some(err)),
            });
        });
    }

    pub(crate) fn add_to_playlist(&mut self, playlist_id: &str, playlist_title: &str, track: &Track) {
        if !self.account.signed_in {
            self.show_error_toast("Sign in to edit playlists", None);
            return;
        }
        let Some(client) = self.client() else { return };
        let (id, title, video_id) = (playlist_id.to_owned(), playlist_title.to_owned(), track.id.clone());
        let handle = self.handle.clone();
        spawn("ytm-playlist-add", move || {
            let result = client.library_edit().add_to_playlist(&id, &video_id).map_err(|err| err.to_string());
            handle.update(move |s, _| match result {
                Ok(()) => {
                    s.show_toast(format!("Added to “{title}”"));
                    s.refresh_after_edit(Some(id));
                }
                Err(err) => s.show_error_toast("Could not add to playlist", Some(err)),
            });
        });
    }

    pub(crate) fn remove_from_playlist(&mut self, playlist_id: &str, index: usize, track: &Track) {
        if !self.account.signed_in {
            self.show_error_toast("Sign in to edit playlists", None);
            return;
        }
        let Some(client) = self.client() else { return };
        let Some(set_video_id) = client
            .discover()
            .playlist_meta(playlist_id)
            .and_then(|meta| meta.set_video_ids.get(index).cloned().flatten())
        else {
            self.show_error_toast("Could not remove this track from the playlist", None);
            return;
        };
        let title = self.collection_title(playlist_id);
        let (id, video_id) = (playlist_id.to_owned(), track.id.clone());
        let handle = self.handle.clone();
        spawn("ytm-playlist-remove", move || {
            let result = client
                .library_edit()
                .remove_from_playlist(&id, &video_id, &set_video_id)
                .map_err(|err| err.to_string());
            handle.update(move |s, _| match result {
                Ok(()) => {
                    s.show_toast(format!("Removed from “{title}”"));
                    s.refresh_after_edit(Some(id));
                }
                Err(err) => s.show_error_toast("Could not remove from playlist", Some(err)),
            });
        });
    }

    pub(crate) fn show_toast(&mut self, message: impl Into<String>) {
        self.library.generation = self.library.generation.wrapping_add(1);
        let generation = self.library.generation;
        self.library.toast = Some(ToastState { message: message.into(), detail: None, error: false, generation });
        self.schedule_toast_clear(generation, Duration::from_secs(4));
    }

    pub(crate) fn show_error_toast(&mut self, message: impl Into<String>, detail: Option<String>) {
        self.library.generation = self.library.generation.wrapping_add(1);
        let generation = self.library.generation;
        self.library.toast = Some(ToastState { message: message.into(), detail, error: true, generation });
        self.schedule_toast_clear(generation, Duration::from_secs(6));
    }

    pub(crate) fn dismiss_toast(&mut self) {
        self.library.toast = None;
    }

    fn schedule_toast_clear(&self, generation: u64, delay: Duration) {
        let handle = self.handle.clone();
        let _ = rune::task::spawn_after("ytm-toast", delay, move || {
            handle.update(move |s, _| {
                if s.library.toast.as_ref().is_some_and(|toast| toast.generation == generation) {
                    s.library.toast = None;
                }
            });
        });
    }

    pub(crate) fn apply_playlist_title(&mut self, id: &str, title: &str) {
        if let Page::Collection(collection) = &mut self.nav.page
            && collection.id == id
        {
            collection.title = title.to_owned();
        }
        let saved = &self.collections.saved;
        if saved.iter().any(|collection| collection.id == id) {
            let mut next = saved.as_ref().clone();
            for collection in &mut next {
                if collection.id == id {
                    collection.title = title.to_owned();
                }
            }
            self.collections.set_cached_saved(next);
        }
    }

    pub(crate) fn reload_open_collection(&mut self, id: &str) {
        if let Page::Collection(collection) = &self.nav.page
            && collection.id == id
        {
            let collection = collection.clone();
            self.reload_collection(&collection);
        }
    }

    pub(crate) fn refresh_saved_collections_now(&mut self) {
        if !self.account.signed_in {
            self.collections.clear_saved();
            return;
        }
        self.collections.invalidate_saved();
        self.refresh_saved_collections();
    }

    pub(crate) fn leave_deleted_collection(&mut self, id: &str) {
        let mut target = Page::Home;
        while let Some(page) = self.nav.back() {
            if !matches!(&page, Page::Collection(collection) if collection.id == id) {
                target = page;
                break;
            }
        }
        self.browse.clear_query();
        self.nav.page = target.clone();
        let tab = match target {
            Page::Recent => Some(LibraryTab::Recent),
            Page::Liked => Some(LibraryTab::Liked),
            _ => None,
        };
        self.browse.select_tab(tab);
        self.enter_current_page();
    }

    fn collection_title(&self, id: &str) -> String {
        if let Page::Collection(collection) = &self.nav.page
            && collection.id == id
        {
            return collection.title.clone();
        }
        self.collections
            .saved
            .iter()
            .find(|collection| collection.id == id)
            .map_or_else(|| "playlist".to_owned(), |collection| collection.title.clone())
    }
}

fn valid_playlist_title(title: &str) -> bool {
    !title.contains('<') && !title.contains('>')
}
