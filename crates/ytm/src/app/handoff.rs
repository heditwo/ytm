//! Picking up what the user played on their phone.
//!
//! The account's YouTube Music history has the last track played on any app. When ytm is idle
//! and signed in, it shows a phone track paused in the player bar with its radio queued, and loads
//! nothing until Play. Tracks the user picked here are never replaced, and playback is never
//! interrupted.

use std::collections::HashMap;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rune::{Tx, WakeKey};
use ytm_core::{Client, Track};

use super::{State, spawn};

const IDLE_RECHECK_ACTIVE: Duration = Duration::from_secs(20);
const IDLE_RECHECK_IDLE: Duration = Duration::from_secs(120);
const HANDOFF_WAKE: WakeKey = WakeKey::new(0x68616E64);
const MIN_CHECK_GAP: Duration = Duration::from_secs(3);
const OWN_PLAY_WINDOW: Duration = Duration::from_secs(6 * 60 * 60);
const HISTORY_LOOKBACK: usize = 10;

#[derive(Default)]
pub(crate) struct Handoff {
    /// The user chose a track in this window; never replace it with a phone track.
    pub(crate) user_picked: bool,
    window_focused: bool,
    request_in_flight: bool,
    last_check: Option<Instant>,
}

impl Handoff {
    /// Clears pending handoff state when the account signs out.
    pub(crate) fn cancel(&mut self) {
        *self = Self::default();
    }

    /// Clears the in-flight flag for a completion that belongs to the current account generation.
    /// Stale completions return false and leave newer request state untouched.
    fn finish_result(&mut self, request_generation: u64, account_generation: u64, signed_in: bool) -> bool {
        if !signed_in || request_generation != account_generation {
            return false;
        }
        self.request_in_flight = false;
        true
    }
}

struct Checked {
    remote: Option<Track>,
    local_newest: Option<Track>,
}

/// The pause between idle history polls: faster while the window can be seen or has focus.
pub(crate) fn idle_poll_interval(focused: bool, visible: bool) -> Duration {
    if focused || visible { IDLE_RECHECK_ACTIVE } else { IDLE_RECHECK_IDLE }
}

pub(crate) fn idle_poll_due(last_check: Option<Instant>, now: Instant, interval: Duration) -> bool {
    last_check.is_none_or(|at| now.saturating_duration_since(at) >= interval)
}

pub(crate) fn can_poll_handoff(
    signed_in: bool,
    user_picked: bool,
    request_in_flight: bool,
    playing: bool,
    buffering: bool,
) -> bool {
    signed_in && !user_picked && !request_in_flight && !playing && !buffering
}

pub(crate) fn own_play_cutoff(now: i64) -> i64 {
    now.saturating_sub(OWN_PLAY_WINDOW.as_secs() as i64)
}

/// The phone track to hand off, from history newest first. Returns `None` when the newest entry
/// is a play ytm reported from this machine inside the window. YouTube history keeps one entry per
/// track, so a newer phone replay of the same track cannot be told apart from our own play. Entries
/// below it are older than our desktop play, and choosing one would hand back an old phone track;
/// so the check waits for the window to expire or for another phone track to reach the top.
pub(crate) fn pick_remote(history: &[Track], own_reports: &HashMap<String, i64>, now: i64) -> Option<Track> {
    let cutoff = own_play_cutoff(now);
    let newest = history.first()?;
    let own = own_reports.get(&newest.id).is_some_and(|&reported_at| reported_at >= cutoff);
    if own { None } else { Some(newest.clone()) }
}

/// Whether YouTube's last track should replace what the player bar shows.
pub(crate) fn should_pick_up(
    remote: &Track,
    local_newest: Option<&Track>,
    queue: &[Track],
    current: Option<usize>,
    playing: bool,
    buffering: bool,
    user_picked: bool,
) -> bool {
    if user_picked || playing || buffering {
        return false;
    }
    if current.and_then(|index| queue.get(index)).is_some_and(|track| track.id == remote.id) {
        return false;
    }
    if local_newest.is_some_and(|local| local.id == remote.id)
        && queue.first().is_some_and(|first| first.id == remote.id)
    {
        return false;
    }
    true
}

impl State {
    /// Arms the next idle recheck with Rune's keyed timer wake, only while handoff can poll.
    /// Called from `poll` and after a check finishes, so idle windows get no timer updates.
    pub(crate) fn schedule_handoff(&mut self, tx: &mut Tx) {
        if self.wants_handoff() {
            self.request_handoff();
            tx.cancel_wake(HANDOFF_WAKE);
            return;
        }
        match self.handoff_delay() {
            Some(delay) => tx.wake_after_key(HANDOFF_WAKE, delay),
            None => tx.cancel_wake(HANDOFF_WAKE),
        }
    }

    /// Called when the window regains focus.
    pub(crate) fn on_window_focus_gained(&mut self) {
        self.on_window_focus(true);
    }

    pub(crate) fn on_window_focus_lost(&mut self) {
        self.on_window_focus(false);
    }

    fn on_window_focus(&mut self, focused: bool) {
        self.handoff.window_focused = focused;
        if focused && self.wants_handoff() {
            self.request_handoff();
        }
    }

    /// Checks once now, such as at startup or after sign-in.
    pub(crate) fn check_handoff(&mut self) {
        if self.wants_handoff() {
            self.request_handoff();
        }
    }

    fn handoff_eligible(&self) -> bool {
        let Some(client) = self.client() else { return false };
        let playback = &self.playback;
        let playing = playback.current.is_some() && !playback.paused;
        can_poll_handoff(
            client.is_signed_in(),
            self.handoff.user_picked,
            self.handoff.request_in_flight,
            playing,
            playback.buffering,
        )
    }

    fn wants_handoff(&self) -> bool {
        self.handoff_eligible() && self.handoff.last_check.is_none_or(|at| at.elapsed() >= MIN_CHECK_GAP)
    }

    fn handoff_delay(&self) -> Option<Duration> {
        if !self.handoff_eligible() {
            return None;
        }
        let interval = idle_poll_interval(self.handoff.window_focused, self.handle.is_visible());
        let now = Instant::now();
        if idle_poll_due(self.handoff.last_check, now, interval) {
            return Some(Duration::ZERO);
        }
        Some(
            self.handoff
                .last_check
                .map_or(Duration::ZERO, |at| interval.saturating_sub(now.saturating_duration_since(at))),
        )
    }

    fn request_handoff(&mut self) {
        let Some(client) = self.client() else { return };
        self.handoff.request_in_flight = true;
        self.handoff.last_check = Some(Instant::now());
        let generation = self.account.generation;
        let handle = self.handle.clone();
        spawn("ytm-handoff", move || {
            let checked = fetch_last_played(&client);
            handle.update_if(move |s, tx| {
                let changed = s.finish_handoff(generation, checked);
                s.schedule_handoff(tx);
                changed
            });
        });
    }

    fn finish_handoff(&mut self, generation: u64, checked: Option<Checked>) -> bool {
        if !self.handoff.finish_result(generation, self.account.generation, self.account.signed_in) {
            return false;
        }
        let Some(client) = self.client() else { return false };
        if !client.is_signed_in() {
            return false;
        }
        let Some(Checked { remote: Some(remote), local_newest }) = checked else { return false };
        let playing = self.playback.current.is_some() && !self.playback.paused;
        let pick = should_pick_up(
            &remote,
            local_newest.as_ref(),
            &self.playback.queue,
            self.playback.current,
            playing,
            self.playback.buffering,
            self.handoff.user_picked,
        );
        if pick {
            self.apply_handoff(remote);
            true
        } else {
            false
        }
    }

    fn apply_handoff(&mut self, track: Track) {
        self.playback.set_pending(&track);
        self.fetch_artwork(track.cover.iter().cloned().collect());
        self.publish_now_playing();
        self.publish_playback();
        self.publish_discord();
        let Some(client) = self.client() else { return };
        let generation = self.account.generation;
        let handle = self.handle.clone();
        spawn("ytm-radio", move || {
            let Ok(radio) = client.catalog().radio(&track.id) else { return };
            handle.update_if(move |s, _| {
                if s.account.generation != generation || !s.account.signed_in {
                    return false;
                }
                if s.playback.pending && s.playback.queue.first().is_some_and(|t| t.id == track.id) {
                    s.playback.queue.extend(radio.into_iter().filter(|t| t.id != track.id));
                    true
                } else {
                    false
                }
            });
        });
    }
}

fn fetch_last_played(client: &Client) -> Option<Checked> {
    let history = match client.catalog().recently_played(HISTORY_LOOKBACK) {
        Ok(history) => history,
        Err(err) => {
            eprintln!("ytm: could not read YouTube history: {err}");
            return None;
        }
    };
    let now = unix_now();
    let own_reports = match client.library().reported_since(own_play_cutoff(now)) {
        Ok(reports) => reports,
        Err(err) => {
            eprintln!("ytm: could not read reported plays: {err}");
            return None;
        }
    };
    let remote = pick_remote(&history, &own_reports, now);
    let local_newest = client.library().recent(1).ok().and_then(|mut tracks| tracks.pop());
    Some(Checked { remote, local_newest })
}

fn unix_now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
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

    fn own(id: &str, at: i64) -> HashMap<String, i64> {
        HashMap::from([(id.to_owned(), at)])
    }

    #[test]
    fn picks_up_an_idle_player_with_a_different_track() {
        let remote = track("phone");
        let local = track("desktop");
        assert!(should_pick_up(&remote, Some(&local), &[], None, false, false, false));
        // Same track as the local last play still shows when nothing is loaded.
        assert!(should_pick_up(&local, Some(&local), &[], None, false, false, false));
    }

    #[test]
    fn never_replaces_playing_buffering_or_user_picked_tracks() {
        let remote = track("phone");
        let queue = vec![track("desktop")];
        assert!(!should_pick_up(&remote, None, &queue, Some(0), true, false, false), "playing");
        assert!(!should_pick_up(&remote, None, &queue, Some(0), false, true, false), "buffering");
        assert!(!should_pick_up(&remote, None, &queue, Some(0), false, false, true), "user picked");
    }

    #[test]
    fn skips_when_the_remote_track_is_already_shown_or_loaded() {
        let remote = track("phone");
        let queue = vec![remote.clone(), track("next")];
        assert!(!should_pick_up(&remote, None, &queue, Some(0), false, false, false));
        assert!(!should_pick_up(&remote, Some(&remote), &queue, None, false, false, false));
    }

    #[test]
    fn picks_the_newest_history_track_not_reported_here() {
        let history = vec![track("phone"), track("older")];
        let now = 100_000;
        assert_eq!(pick_remote(&history, &HashMap::new(), now).unwrap().id, "phone");
        // A play reported from this desktop long ago no longer hides a phone play.
        assert_eq!(pick_remote(&history, &own("phone", own_play_cutoff(now) - 1), now).unwrap().id, "phone");
        // A phone play above an older own play is still newer than our desktop activity.
        let history = vec![track("phone"), track("desktop")];
        assert_eq!(pick_remote(&history, &own("desktop", now - 60), now).unwrap().id, "phone");
    }

    #[test]
    fn skips_an_own_play_and_does_not_fall_back_to_an_older_entry() {
        let history = vec![track("desktop"), track("phone")];
        let now = 100_000;
        assert!(pick_remote(&history, &own("desktop", now - 60), now).is_none());
        assert!(pick_remote(&history, &own("desktop", own_play_cutoff(now)), now).is_none());
        assert!(pick_remote(&[], &HashMap::new(), now).is_none());
    }

    #[test]
    fn stale_handoff_results_are_ignored_after_sign_out_or_account_change() {
        let mut handoff = Handoff { request_in_flight: true, ..Handoff::default() };
        assert!(!handoff.finish_result(0, 1, false), "signed out");
        assert!(handoff.request_in_flight, "stale completion does not clear a newer request flag");
        assert!(!handoff.finish_result(0, 1, true), "old account generation");
        assert!(handoff.request_in_flight);
        assert!(handoff.finish_result(1, 1, true));
        assert!(!handoff.request_in_flight);

        handoff.request_in_flight = true;
        handoff.user_picked = true;
        handoff.cancel();
        assert!(!handoff.request_in_flight, "sign-out cancels pending handoff work");
        assert!(!handoff.user_picked);
        assert!(!handoff.finish_result(1, 1, false), "a result arriving after sign-out is ignored");
    }

    #[test]
    fn idle_polls_are_faster_while_focused_or_visible() {
        assert_eq!(idle_poll_interval(true, true), Duration::from_secs(20));
        assert_eq!(idle_poll_interval(false, true), Duration::from_secs(20));
        assert_eq!(idle_poll_interval(true, false), Duration::from_secs(20));
        assert_eq!(idle_poll_interval(false, false), Duration::from_secs(120));
    }

    #[test]
    fn idle_poll_runs_only_after_the_interval_and_when_idle_and_signed_in() {
        let base = Instant::now();
        let interval = Duration::from_secs(20);
        assert!(idle_poll_due(None, base, interval));
        assert!(!idle_poll_due(Some(base), base + Duration::from_secs(19), interval));
        assert!(idle_poll_due(Some(base), base + interval, interval));

        assert!(can_poll_handoff(true, false, false, false, false));
        assert!(!can_poll_handoff(false, false, false, false, false), "signed out");
        assert!(!can_poll_handoff(true, true, false, false, false), "user picked");
        assert!(!can_poll_handoff(true, false, true, false, false), "request in flight");
        assert!(!can_poll_handoff(true, false, false, true, false), "playing");
        assert!(!can_poll_handoff(true, false, false, false, true), "buffering");
    }
}
