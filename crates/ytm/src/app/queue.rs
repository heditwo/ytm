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

fn occurrence_of(queue: &[Track], index: usize) -> usize {
    let id = &queue[index].id;
    queue[..index].iter().filter(|track| track.id == *id).count()
}

fn find_occurrence(tracks: &[Track], id: &str, occurrence: usize) -> Option<usize> {
    tracks.iter().enumerate().filter(|(_, track)| track.id == id).nth(occurrence).map(|(index, _)| index)
}

fn occurrence_excluding(queue: &[Track], index: usize, skip: usize) -> usize {
    let id = &queue[index].id;
    let end = index.min(queue.len());
    queue[..end].iter().enumerate().filter(|(position, track)| *position != skip && track.id == *id).count()
}

/// Inserts after the playing track and keeps the shuffle restore order in step.
pub(crate) fn insert_next_with_shuffle(
    queue: &mut Vec<Track>,
    current: Option<usize>,
    original: &mut Option<Vec<Track>>,
    track: Track,
) -> usize {
    let anchor = current
        .filter(|&index| index < queue.len())
        .map(|index| (queue[index].id.clone(), occurrence_of(queue, index)));
    let original_track = track.clone();
    let at = insert_next(queue, current, track);
    if let Some(original) = original.as_mut() {
        match anchor {
            Some((id, occurrence)) => {
                let position = find_occurrence(original, &id, occurrence).map_or(original.len(), |index| index + 1);
                original.insert(position.min(original.len()), original_track);
            }
            None => original.insert(0, original_track),
        }
    }
    at
}

/// Appends a track and adds it to the end of the shuffle restore order.
pub(crate) fn append_with_shuffle(queue: &mut Vec<Track>, original: &mut Option<Vec<Track>>, track: Track) -> usize {
    let original_track = track.clone();
    let at = append(queue, track);
    if let Some(original) = original.as_mut() {
        original.push(original_track);
    }
    at
}

/// Removes a row and the matching occurrence from the shuffle restore order.
pub(crate) fn remove_with_shuffle(
    queue: &mut Vec<Track>,
    current: &mut Option<usize>,
    original: &mut Option<Vec<Track>>,
    index: usize,
) -> bool {
    if index >= queue.len() {
        return false;
    }
    let id = queue[index].id.clone();
    let occurrence = occurrence_of(queue, index);
    if !remove(queue, current, index) {
        return false;
    }
    if let Some(original) = original.as_mut() {
        let position =
            find_occurrence(original, &id, occurrence).or_else(|| original.iter().rposition(|track| track.id == id));
        if let Some(position) = position {
            original.remove(position);
        }
    }
    true
}

/// Moves a row and moves the same track relative to its new queue neighbours in the shuffle
/// restore order.
pub(crate) fn move_item_with_shuffle(
    queue: &mut Vec<Track>,
    current: &mut Option<usize>,
    original: &mut Option<Vec<Track>>,
    from: usize,
    to: usize,
) -> bool {
    if from >= queue.len() || from == to {
        return false;
    }
    let moved_id = queue[from].id.clone();
    let moved_occurrence = occurrence_of(queue, from);
    if !move_item(queue, current, from, to) {
        return false;
    }
    let Some(original) = original.as_mut() else { return true };
    let Some(position) = find_occurrence(original, &moved_id, moved_occurrence)
        .or_else(|| original.iter().rposition(|track| track.id == moved_id))
    else {
        return true;
    };
    let moved = original.remove(position);
    let new_index = to.min(queue.len().saturating_sub(1));
    let mut insert_at = None;
    if new_index > 0 {
        let predecessor = new_index - 1;
        let occurrence = occurrence_excluding(queue, predecessor, new_index);
        if let Some(index) = find_occurrence(original, &queue[predecessor].id, occurrence) {
            insert_at = Some(index + 1);
        }
    }
    if insert_at.is_none() && new_index + 1 < queue.len() {
        let successor = new_index + 1;
        let occurrence = occurrence_excluding(queue, successor, new_index);
        if let Some(index) = find_occurrence(original, &queue[successor].id, occurrence) {
            insert_at = Some(index);
        }
    }
    let position = insert_at.unwrap_or(original.len()).min(original.len());
    original.insert(position, moved);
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
        let current = self.playback.current;
        insert_next_with_shuffle(&mut self.playback.queue, current, &mut self.playback.shuffle_original, track);
        self.prefetch_next();
    }

    pub(crate) fn add_to_queue(&mut self, track: Track) {
        append_with_shuffle(&mut self.playback.queue, &mut self.playback.shuffle_original, track);
    }

    pub(crate) fn remove_from_queue(&mut self, index: usize) {
        if index >= self.playback.queue.len() {
            return;
        }
        if self.playback.current == Some(index) {
            self.stop();
        }
        let mut current = self.playback.current;
        remove_with_shuffle(&mut self.playback.queue, &mut current, &mut self.playback.shuffle_original, index);
        self.playback.current = current;
    }

    pub(crate) fn move_queue_item(&mut self, from: usize, to: usize) {
        let mut current = self.playback.current;
        if move_item_with_shuffle(&mut self.playback.queue, &mut current, &mut self.playback.shuffle_original, from, to)
        {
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
        self.playback.shuffle_original = None;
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
    fn shuffle_restore_order_tracks_insert_remove_move_and_append() {
        let base = queue(&["a", "b", "c", "d", "e"]);
        let mut q = base.clone();
        let mut original = Some(base);
        let mut current = Some(0);

        // Moving a track in the shuffled view keeps that order in the restore order.
        assert!(move_item_with_shuffle(&mut q, &mut current, &mut original, 4, 1));
        assert_eq!(ids(&q), ["a", "e", "b", "c", "d"]);
        assert_eq!(ids(original.as_ref().unwrap()), ["a", "e", "b", "c", "d"]);
        assert_eq!(playing_id(&q, current), Some("a"));

        // Play next inserts after the playing track in both orders.
        let at = insert_next_with_shuffle(&mut q, current, &mut original, track("x"));
        assert_eq!(at, 1);
        assert_eq!(ids(&q), ["a", "x", "e", "b", "c", "d"]);
        assert_eq!(ids(original.as_ref().unwrap()), ["a", "x", "e", "b", "c", "d"]);

        // Appending adds the track to the end of both orders.
        append_with_shuffle(&mut q, &mut original, track("f"));
        assert_eq!(ids(original.as_ref().unwrap()), ["a", "x", "e", "b", "c", "d", "f"]);

        // Removing a row removes the same track from the restore order.
        let remove_at = q.iter().position(|track| track.id == "c").unwrap();
        assert!(remove_with_shuffle(&mut q, &mut current, &mut original, remove_at));
        assert_eq!(ids(&q), ["a", "x", "e", "b", "d", "f"]);
        assert_eq!(ids(original.as_ref().unwrap()), ["a", "x", "e", "b", "d", "f"]);

        // Moving an upcoming row to the front keeps its new neighbour order on restore.
        let from = q.iter().position(|track| track.id == "e").unwrap();
        assert!(move_item_with_shuffle(&mut q, &mut current, &mut original, from, 0));
        assert_eq!(ids(&q), ["e", "a", "x", "b", "d", "f"]);
        assert_eq!(ids(original.as_ref().unwrap()), ["e", "a", "x", "b", "d", "f"]);
        assert_eq!(playing_id(&q, current), Some("a"));

        // Turning shuffle off restores the edited original order and follows the current track.
        let mut restored_queue = q.clone();
        let original = original.take().unwrap();
        let restored = super::super::playback::restore_order(&mut restored_queue, current, original.clone());
        assert_eq!(ids(&restored_queue), ids(&original));
        assert_eq!(playing_id(&restored_queue, restored), Some("a"));
    }

    #[test]
    fn shuffle_restore_keeps_duplicate_tracks_consistent() {
        let original = queue(&["a", "b", "a", "c"]);
        let mut q = original.clone();
        let mut original_order = Some(original);
        let mut current = Some(1);
        let remove_at = q.iter().position(|track| track.id == "a").unwrap();
        assert!(remove_with_shuffle(&mut q, &mut current, &mut original_order, remove_at));
        assert_eq!(ids(original_order.as_ref().unwrap()), ["b", "a", "c"]);
        let from = q.iter().position(|track| track.id == "c").unwrap();
        assert!(move_item_with_shuffle(&mut q, &mut current, &mut original_order, from, 0));
        assert_eq!(ids(original_order.as_ref().unwrap()), ["c", "b", "a"]);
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
