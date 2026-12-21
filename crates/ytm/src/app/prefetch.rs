//! Stream prefetching: the next track in the queue and the row under the pointer.
//!
//! `Streams::resolve` caches successful URLs, so resolving ahead of a click makes it instant.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;
use std::time::Duration;

use ytm_core::Client;

use super::{State, spawn};

/// How long the pointer must rest on a row before its stream resolves.
pub(crate) const HOVER_DELAY: Duration = Duration::from_millis(150);
const MAX_HOVER_RESOLVES: usize = 2;
const RESOLVED_MEMORY: usize = 64;

#[derive(Default)]
pub(crate) struct Prefetch {
    /// Tracks with a resolve request running now.
    in_flight: HashSet<String>,
    /// Hover resolves counted against [`MAX_HOVER_RESOLVES`].
    hover_in_flight: HashSet<String>,
    /// Recently resolved tracks, newest last, so another hover skips them.
    resolved: VecDeque<String>,
}

impl Prefetch {
    fn is_known(&self, id: &str) -> bool {
        self.in_flight.contains(id) || self.resolved.iter().any(|resolved| resolved == id)
    }

    fn begin_hover(&mut self, id: &str) -> bool {
        if self.is_known(id) || self.hover_in_flight.len() >= MAX_HOVER_RESOLVES {
            return false;
        }
        self.in_flight.insert(id.to_owned());
        self.hover_in_flight.insert(id.to_owned());
        true
    }

    fn begin(&mut self, id: &str) -> bool {
        if self.is_known(id) {
            return false;
        }
        self.in_flight.insert(id.to_owned());
        true
    }

    fn finish(&mut self, id: &str, resolved: bool) {
        self.in_flight.remove(id);
        self.hover_in_flight.remove(id);
        if resolved {
            if self.resolved.len() >= RESOLVED_MEMORY {
                self.resolved.pop_front();
            }
            self.resolved.push_back(id.to_owned());
        }
    }
}

impl State {
    /// Resolves the stream for the row under the pointer after it has rested there. Rune's
    /// `hover_delays` cancels a pass that leaves before the delay.
    pub(crate) fn hovered(&mut self, track_id: &str) {
        let Some(client) = self.client() else { return };
        if !self.prefetch.begin_hover(track_id) {
            return;
        }
        self.resolve_in_background(client, track_id.to_owned());
    }

    /// Resolving a stream can take seconds, so resolve the next track while this one plays.
    pub(crate) fn prefetch_next(&mut self) {
        let next = self.playback.current.and_then(|i| self.playback.queue.get(i + 1));
        let (Some(client), Some(next)) = (self.client(), next) else { return };
        let id = next.id.clone();
        if !self.prefetch.begin(&id) {
            return;
        }
        self.resolve_in_background(client, id);
    }

    fn resolve_in_background(&self, client: Arc<Client>, id: String) {
        let handle = self.handle.clone();
        let resolved_id = id.clone();
        spawn("ytm-prefetch", move || {
            let resolved = client.streams().resolve(&resolved_id).is_ok();
            handle.update(move |s, tx| {
                s.prefetch.finish(&id, resolved);
                tx.live_only();
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use rune::{Cx, El, Env, Runtime, el};

    use super::*;

    #[test]
    fn hover_gating_skips_known_tracks_and_caps_in_flight_resolves() {
        let mut prefetch = Prefetch::default();
        assert!(prefetch.begin_hover("a"));
        assert!(!prefetch.begin_hover("a"), "in flight");
        assert!(prefetch.begin_hover("b"));
        assert!(!prefetch.begin_hover("c"), "at the cap of two hover resolves");

        prefetch.finish("a", true);
        assert!(!prefetch.begin_hover("a"), "already resolved");
        assert!(prefetch.begin_hover("c"), "a slot is free");
        prefetch.finish("b", false);
        assert!(prefetch.begin_hover("b"), "a failed resolve can retry");
        prefetch.finish("c", true);
        prefetch.finish("b", true);
        assert!(!prefetch.begin_hover("b"), "resolved after retry");
    }

    #[test]
    fn hover_delay_resolves_only_after_the_pointer_rests() {
        #[derive(Default)]
        struct S {
            requested: Vec<&'static str>,
            prefetch: Prefetch,
        }
        fn view(_: &S, _: &mut Cx<S>) -> El {
            el().key("row").size(200.0, 60.0).hover_delays(HOVER_DELAY, Duration::ZERO).on_hover_change(
                |s: &mut S, inside, tx| {
                    if inside && s.prefetch.begin_hover("track") {
                        s.requested.push("track");
                    }
                    tx.live_only();
                },
            )
        }

        let mut rt = Runtime::new(S::default(), view, (200.0, 100.0), Env::new(true, 1.0));
        rt.frame(0.0);
        rt.pointer_move(20.0, 20.0);
        rt.frame(0.1);
        assert!(rt.state.requested.is_empty(), "must rest for HOVER_DELAY");
        rt.pointer_leave();
        rt.frame(0.1);
        assert!(rt.state.requested.is_empty(), "leaving cancels the wait");

        rt.pointer_move(20.0, 20.0);
        rt.frame(0.16);
        assert_eq!(rt.state.requested, ["track"]);
    }
}
