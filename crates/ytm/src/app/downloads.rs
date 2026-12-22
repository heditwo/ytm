use std::sync::Arc;

use ytm_core::{ActiveDownload, Collection, DownloadsSnapshot, Track};

use super::{State, spawn};

/// Downloads shown in the Downloads page and reflected in menus and collection headers.
#[derive(Default)]
pub(crate) struct DownloadsUi {
    pub(crate) snapshot: DownloadsSnapshot,
    events_started: bool,
}

impl DownloadsUi {
    pub(crate) fn set_scene(&mut self, snapshot: DownloadsSnapshot) {
        self.snapshot = snapshot;
    }

    pub(crate) fn is_downloaded(&self, track_id: &str) -> bool {
        self.snapshot.track(track_id).is_some()
    }

    pub(crate) fn active(&self, track_id: &str) -> Option<&ActiveDownload> {
        self.snapshot.active.iter().find(|active| active.track.id == track_id)
    }

    /// How many tracks of a downloaded collection are on disk, out of its total.
    pub(crate) fn collection_progress(&self, collection_id: &str) -> Option<(usize, usize)> {
        self.snapshot
            .collections
            .iter()
            .find(|entry| entry.collection.id == collection_id)
            .map(|entry| (entry.downloaded, entry.track_ids.len()))
    }
}

impl State {
    /// Loads the persisted downloads and starts listening for progress events.
    pub(crate) fn load_downloads(&mut self) {
        let Some(client) = self.client() else { return };
        let snapshot = client.downloads().snapshot();
        self.apply_downloads_snapshot(snapshot);
        if self.downloads.events_started {
            return;
        }
        self.downloads.events_started = true;
        let events = client.downloads().subscribe();
        let weak = Arc::downgrade(&client);
        let handle = self.handle.clone();
        if let Err(err) = std::thread::Builder::new().name("ytm-download-events".into()).spawn(move || {
            while events.recv().is_ok() {
                let Some(client) = weak.upgrade() else { break };
                let snapshot = client.downloads().snapshot();
                let handle = handle.clone();
                handle.update(move |s, _| s.apply_downloads_snapshot(snapshot));
            }
        }) {
            eprintln!("ytm: could not start download events: {err}");
        }
    }

    /// Refreshes downloads when the page opens, in case events started late.
    pub(crate) fn ensure_downloads(&mut self) {
        let Some(client) = self.client() else { return };
        let snapshot = client.downloads().snapshot();
        self.apply_downloads_snapshot(snapshot);
    }

    fn apply_downloads_snapshot(&mut self, snapshot: DownloadsSnapshot) {
        let covers = snapshot_covers(&snapshot);
        self.downloads.snapshot = snapshot;
        if !covers.is_empty() {
            self.fetch_artwork(covers);
        }
    }

    pub(crate) fn download_track(&mut self, track: &Track) {
        let Some(client) = self.client() else { return };
        let track = track.clone();
        let title = track.title.clone();
        let handle = self.handle.clone();
        spawn("ytm-download-track", move || {
            let result = client.downloads().download_track(&track);
            let snapshot = client.downloads().snapshot();
            handle.update(move |s, _| match result {
                Ok(()) => {
                    s.apply_downloads_snapshot(snapshot);
                    s.show_toast(format!("Downloading {title}"));
                }
                Err(err) => s.error = Some(format!("Could not download {title}: {err}")),
            });
        });
    }

    pub(crate) fn remove_download(&mut self, track_id: &str) {
        let Some(client) = self.client() else { return };
        let track_id = track_id.to_owned();
        let handle = self.handle.clone();
        spawn("ytm-remove-download", move || {
            let result = client.downloads().remove_track(&track_id);
            let snapshot = client.downloads().snapshot();
            handle.update(move |s, _| match result {
                Ok(()) => {
                    s.apply_downloads_snapshot(snapshot);
                    s.show_toast("Download removed");
                }
                Err(err) => s.error = Some(format!("Could not remove download: {err}")),
            });
        });
    }

    pub(crate) fn download_collection(&mut self, collection: Collection) {
        let Some(client) = self.client() else { return };
        let cached = self.collections.tracks(&collection.id).to_vec();
        let title = collection.title.clone();
        let handle = self.handle.clone();
        spawn("ytm-download-collection", move || {
            let tracks = if cached.is_empty() {
                let mut all = Vec::new();
                if let Err(err) = client.discover().tracks(&collection, |page| all.extend_from_slice(page)) {
                    handle.update(move |s, _| {
                        s.error = Some(format!("Could not download {title}: {err}"));
                    });
                    return;
                }
                all
            } else {
                cached
            };
            if tracks.is_empty() {
                handle.update(|s, _| s.show_toast("No tracks to download"));
                return;
            }
            let count = tracks.len();
            let title = collection.title.clone();
            let result = client.downloads().download_collection(&collection, &tracks);
            let snapshot = client.downloads().snapshot();
            handle.update(move |s, _| match result {
                Ok(()) => {
                    s.apply_downloads_snapshot(snapshot);
                    s.show_toast(format!("Downloading {count} tracks from {title}"));
                }
                Err(err) => s.error = Some(format!("Could not download {title}: {err}")),
            });
        });
    }

    pub(crate) fn remove_collection_download(&mut self, collection: &Collection) {
        let Some(client) = self.client() else { return };
        let id = collection.id.clone();
        let title = collection.title.clone();
        let handle = self.handle.clone();
        spawn("ytm-remove-collection-download", move || {
            let result = client.downloads().remove_collection(&id);
            let snapshot = client.downloads().snapshot();
            handle.update(move |s, _| match result {
                Ok(()) => {
                    s.apply_downloads_snapshot(snapshot);
                    s.show_toast(format!("Removed download for {title}"));
                }
                Err(err) => s.error = Some(format!("Could not remove download for {title}: {err}")),
            });
        });
    }

    /// Retries a failed download. The partial file on disk is kept for resume.
    pub(crate) fn retry_download(&mut self, track: &Track) {
        self.download_track(track);
    }

    pub(crate) fn play_all_downloads(&mut self) {
        let tracks: Vec<Track> = self.downloads.snapshot.tracks.iter().map(|entry| entry.track.clone()).collect();
        if tracks.is_empty() {
            return;
        }
        self.play_tracks(tracks, 0, false);
    }

    pub(crate) fn play_downloaded(&mut self, track_id: &str) {
        let tracks: Vec<Track> = self.downloads.snapshot.tracks.iter().map(|entry| entry.track.clone()).collect();
        let Some(index) = tracks.iter().position(|track| track.id == track_id) else { return };
        self.play_tracks(tracks, index, false);
    }

    pub(crate) fn play_downloaded_collection(&mut self, collection_id: &str) {
        let tracks = self.downloads.snapshot.collection_tracks(collection_id);
        if tracks.is_empty() {
            return;
        }
        self.play_tracks(tracks, 0, false);
    }
}

fn snapshot_covers(snapshot: &DownloadsSnapshot) -> Vec<String> {
    let mut covers: Vec<String> = snapshot
        .tracks
        .iter()
        .filter_map(|entry| entry.track.cover.clone())
        .chain(snapshot.collections.iter().filter_map(|entry| entry.collection.cover.clone()))
        .collect();
    covers.sort();
    covers.dedup();
    covers
}
