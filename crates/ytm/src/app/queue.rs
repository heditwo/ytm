//! Queue edits: play next, add, remove, reorder and clear, keeping the playing track marked.

use rune_kit::SortableState;
use ytm_core::Track;

use super::State;

#[derive(Default)]
pub(crate) struct QueueUi {
    pub(crate) sortable: SortableState,
}

/// Stable id for a queue row: the video id plus an occurrence suffix for repeated tracks.
pub(crate) fn row_id(queue: &[Track], index: usize) -> String {
    let track = &queue[index];
    let occurrence = queue[..index].iter().filter(|other| other.id == track.id).count();
    if occurrence == 0 { track.id.clone() } else { format!("{}#{}", track.id, occurrence + 1) }
}

/// Where "Play next" inserts: after the playing track, or at the front when nothing plays.
pub(crate) fn play_next_index(queue: &[Track], current: Option<usize>) -> usize {
    match current {
        Some(index) if index < queue.len() => index + 1,
        _ => 0,
    }
}

pub(crate) fn insert_next(queue: &mut Vec<Track>, current: Option<usize>, track: Track) -> usize {
    let at = play_next_index(queue, current);
    queue.insert(at, track);
    at
}

pub(crate) fn append(queue: &mut Vec<Track>, track: Track) -> usize {
    queue.push(track);
    queue.len() - 1
}

/// Removes the row at `index` and returns false when it is out of range. Removing the playing
/// track clears `current`; removing an earlier track shifts `current` down with its track.
pub(crate) fn remove(queue: &mut Vec<Track>, current: &mut Option<usize>, index: usize) -> bool {
    if index >= queue.len() {
        return false;
    }
    queue.remove(index);
    if let Some(at) = *current {
        if at == index {
            *current = None;
        } else if index < at {
            *current = Some(at - 1);
        }
    }
    true
}

/// Moves the row at `from` to the post-removal insertion index `to`, keeping `current` on the
/// same track.
pub(crate) fn move_item(queue: &mut Vec<Track>, current: &mut Option<usize>, from: usize, to: usize) -> bool {
    if from >= queue.len() || from == to {
        return false;
    }
    let item = queue.remove(from);
    let at = to.min(queue.len());
    queue.insert(at, item);
    if let Some(index) = *current {
        *current = if index == from {
            Some(at)
        } else {
            let after_remove = if from < index { index - 1 } else { index };
            if at <= after_remove { Some(after_remove + 1) } else { Some(after_remove) }
        };
    }
    true
}

impl State {
    pub(crate) fn play_next(&mut self, track: Track) {
        insert_next(&mut self.playback.queue, self.playback.current, track);
        self.prefetch_next();
    }

    pub(crate) fn add_to_queue(&mut self, track: Track) {
        append(&mut self.playback.queue, track);
    }

    pub(crate) fn remove_from_queue(&mut self, index: usize) {
        if index >= self.playback.queue.len() {
            return;
        }
        if self.playback.current == Some(index) {
            self.stop();
        }
        let mut current = self.playback.current;
        remove(&mut self.playback.queue, &mut current, index);
        self.playback.current = current;
    }

    pub(crate) fn move_queue_item(&mut self, from: usize, to: usize) {
        let mut current = self.playback.current;
        if move_item(&mut self.playback.queue, &mut current, from, to) {
            self.playback.current = current;
            self.prefetch_next();
        }
    }

    pub(crate) fn clear_queue(&mut self) {
        if self.playback.queue.is_empty() && self.playback.current.is_none() {
            return;
        }
        self.stop();
        self.playback.queue.clear();
        self.playback.current = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: &str) -> Track {
        Track {
            id: id.into(),
            title: format!("Title {id}"),
            artists: "Artist".into(),
            artist_links: Vec::new(),
            album: None,
            album_id: None,
            duration: Some(180),
            cover: None,
        }
    }

    fn queue(ids: &[&str]) -> Vec<Track> {
        ids.iter().map(|id| track(id)).collect()
    }

    fn ids(queue: &[Track]) -> Vec<&str> {
        queue.iter().map(|t| t.id.as_str()).collect()
    }

    fn playing_id(queue: &[Track], current: Option<usize>) -> Option<&str> {
        current.and_then(|i| queue.get(i)).map(|t| t.id.as_str())
    }

    #[test]
    fn play_next_inserts_after_the_playing_track() {
        let mut q = queue(&["a", "b", "c"]);
        let mut current = Some(1);
        let at = insert_next(&mut q, current, track("x"));
        assert_eq!(at, 2);
        assert_eq!(ids(&q), ["a", "b", "x", "c"]);
        assert_eq!(current, Some(1));
        assert_eq!(playing_id(&q, current), Some("b"));

        current = None;
        let at = insert_next(&mut q, current, track("y"));
        assert_eq!(at, 0);
        assert_eq!(ids(&q), ["y", "a", "b", "x", "c"]);
        assert_eq!(playing_id(&q, current), None);
    }

    #[test]
    fn add_to_queue_appends_without_moving_current() {
        let mut q = queue(&["a", "b"]);
        let current = Some(0);
        assert_eq!(append(&mut q, track("c")), 2);
        assert_eq!(ids(&q), ["a", "b", "c"]);
        assert_eq!(playing_id(&q, current), Some("a"));
    }

    #[test]
    fn removing_before_current_keeps_the_same_track_playing() {
        let mut q = queue(&["a", "b", "c", "d"]);
        let mut current = Some(2);
        assert!(remove(&mut q, &mut current, 0));
        assert_eq!(ids(&q), ["b", "c", "d"]);
        assert_eq!(current, Some(1));
        assert_eq!(playing_id(&q, current), Some("c"));

        assert!(remove(&mut q, &mut current, 2));
        assert_eq!(ids(&q), ["b", "c"]);
        assert_eq!(current, Some(1), "removing after current does not shift it");
        assert_eq!(playing_id(&q, current), Some("c"));
    }

    #[test]
    fn removing_current_clears_it_and_out_of_range_is_ignored() {
        let mut q = queue(&["a", "b", "c"]);
        let mut current = Some(1);
        assert!(remove(&mut q, &mut current, 1));
        assert_eq!(ids(&q), ["a", "c"]);
        assert_eq!(current, None);
        assert!(!remove(&mut q, &mut current, 9));
        assert_eq!(ids(&q), ["a", "c"]);
    }

    #[test]
    fn moving_keeps_current_on_the_playing_track() {
        let mut q = queue(&["a", "b", "c", "d"]);

        // Move the playing track down.
        let mut current = Some(1);
        assert!(move_item(&mut q, &mut current, 1, 3));
        assert_eq!(ids(&q), ["a", "c", "d", "b"]);
        assert_eq!(current, Some(3));
        assert_eq!(playing_id(&q, current), Some("b"));

        // Move the playing track up.
        assert!(move_item(&mut q, &mut current, 3, 0));
        assert_eq!(ids(&q), ["b", "a", "c", "d"]);
        assert_eq!(current, Some(0));
        assert_eq!(playing_id(&q, current), Some("b"));

        // Move a row across the playing row in both directions.
        assert!(move_item(&mut q, &mut current, 2, 0));
        assert_eq!(ids(&q), ["c", "b", "a", "d"]);
        assert_eq!(current, Some(1));
        assert_eq!(playing_id(&q, current), Some("b"));

        assert!(move_item(&mut q, &mut current, 0, 3));
        assert_eq!(ids(&q), ["b", "a", "d", "c"]);
        assert_eq!(current, Some(0));
        assert_eq!(playing_id(&q, current), Some("b"));

        assert!(!move_item(&mut q, &mut current, 2, 2));
        assert!(!move_item(&mut q, &mut current, 9, 0));
    }

    #[test]
    fn queue_row_ids_are_stable_for_repeats() {
        let q = queue(&["a", "b", "a", "a"]);
        assert_eq!(row_id(&q, 0), "a");
        assert_eq!(row_id(&q, 1), "b");
        assert_eq!(row_id(&q, 2), "a#2");
        assert_eq!(row_id(&q, 3), "a#3");
    }
}
