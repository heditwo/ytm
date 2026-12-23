use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

use libmpv2::events::{Event, PropertyData};
use libmpv2::{Format, Mpv, mpv_end_file_reason};

use crate::crossfade::{CROSSFADE_UPDATE_HZ, MANUAL_FADE_SECONDS, equal_power_gains, manual_fade_gain};
use crate::{Result, Stream};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlayerEvent {
    /// Seconds into the track, about 15 Hz while playing.
    Position(f64),
    /// Track length in seconds, once open.
    Duration(f64),
    Paused(bool),
    /// Track played to the end.
    Ended,
    /// mpv reported end of file well before the track duration.
    EndedEarly {
        position: f64,
    },
    /// mpv could not open or decode the stream.
    Failed,
    /// Crossfade finished; the incoming track is active and its duration and position follow.
    Switched,
}

/// Playback through two libmpv instances, so tracks can crossfade: the next starts muted on
/// the idle instance while volumes follow an equal-power curve, then roles swap. Methods return
/// at once; progress arrives as [`PlayerEvent`]s from the audible track.
#[derive(Clone)]
pub struct Player {
    shared: Arc<Shared>,
}

impl std::fmt::Debug for Player {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Player").finish_non_exhaustive()
    }
}

/// Active crossfade gains and volumes.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CrossfadeSnapshot {
    pub active_slot: usize,
    pub progress: f64,
    /// Outgoing gain, 1 to 0.
    pub outgoing_gain: f64,
    /// Incoming gain, 0 to 1.
    pub incoming_gain: f64,
    /// Volume sent to the outgoing mpv, in percent.
    pub outgoing_volume: f64,
    /// Volume sent to the incoming mpv, in percent.
    pub incoming_volume: f64,
}

const POSITION: u64 = 1;
const DURATION: u64 = 2;
const PAUSE: u64 = 3;

#[derive(Debug, Clone, Copy)]
enum Phase {
    Idle,
    Crossfade { from: usize, to: usize, start: Instant, duration: f64 },
    ManualFade { old: usize, start: Instant },
}

struct State {
    active: usize,
    has_track: [bool; 2],
    user_volume: f64,
    muted: bool,
    paused: bool,
    phase: Phase,
    generation: u64,
    duration: [f64; 2],
    position: [f64; 2],
}

impl Default for State {
    fn default() -> Self {
        Self {
            active: 0,
            has_track: [false; 2],
            user_volume: 100.0,
            muted: false,
            paused: false,
            phase: Phase::Idle,
            generation: 0,
            duration: [0.0; 2],
            position: [0.0; 2],
        }
    }
}

struct Shared {
    slots: OnceLock<[Arc<Mpv>; 2]>,
    state: Mutex<State>,
    /// Keeps callbacks in order across mpv event threads and the timer.
    dispatch: Mutex<()>,
    on_event: Mutex<Box<dyn FnMut(PlayerEvent) + Send>>,
}

impl Shared {
    fn mpv(&self, slot: usize) -> Arc<Mpv> {
        Arc::clone(&self.slots.get().expect("mpv slots are initialized")[slot])
    }

    fn emit(&self, event: PlayerEvent) {
        let mut callback = self.on_event.lock().unwrap();
        callback(event);
    }

    fn set_slot_volume(&self, slot: usize, percent: f64) -> Result<()> {
        self.mpv(slot).set_property("volume", mpv_volume(percent))?;
        Ok(())
    }

    fn apply_volumes(&self, state: &State) -> Result<()> {
        let base = base_volume(state);
        match state.phase {
            Phase::Idle => {
                if state.has_track[state.active] {
                    self.set_slot_volume(state.active, base)?;
                }
            }
            Phase::Crossfade { from, to, start, duration } => {
                let progress = ((Instant::now() - start).as_secs_f64() / duration).clamp(0.0, 1.0);
                let (out, incoming) = equal_power_gains(progress);
                self.set_slot_volume(from, base * out)?;
                self.set_slot_volume(to, base * incoming)?;
            }
            Phase::ManualFade { old, start } => {
                let progress = ((Instant::now() - start).as_secs_f64() / MANUAL_FADE_SECONDS).clamp(0.0, 1.0);
                self.set_slot_volume(old, base * manual_fade_gain(progress))?;
                if state.has_track[state.active] {
                    self.set_slot_volume(state.active, base)?;
                }
            }
        }
        Ok(())
    }
}

impl Player {
    /// Starts both mpv instances; `on_event` runs on mpv's and the timer's threads.
    pub fn new(on_event: impl FnMut(PlayerEvent) + Send + 'static) -> Result<Self> {
        let shared = Arc::new(Shared {
            slots: OnceLock::new(),
            state: Mutex::new(State::default()),
            dispatch: Mutex::new(()),
            on_event: Mutex::new(Box::new(on_event)),
        });
        let first = create_slot(&shared, 0)?;
        let second = create_slot(&shared, 1)?;
        let _ = shared.slots.set([first, second]);
        Ok(Self { shared })
    }

    /// Plays a new track; a playing track fades out over 150 ms on the other instance.
    pub fn load(&self, stream: &Stream) -> Result<()> {
        let timer = {
            let _dispatch = self.shared.dispatch.lock().unwrap();
            let mut state = self.shared.state.lock().unwrap();
            self.load_locked(&mut state, stream)?
        };
        if let Some(generation) = timer {
            spawn_timer(Arc::clone(&self.shared), generation);
        }
        Ok(())
    }

    fn load_locked(&self, state: &mut State, stream: &Stream) -> Result<Option<u64>> {
        let base = base_volume(state);
        let old_active = state.active;
        state.generation += 1;
        let generation = state.generation;
        state.phase = Phase::Idle;
        if state.has_track[old_active] {
            let old = old_active;
            let target = 1 - old;
            let target_mpv = self.shared.mpv(target);
            let _ = target_mpv.command("stop", &[]);
            state.has_track[target] = false;
            state.duration[target] = 0.0;
            state.position[target] = 0.0;
            if let Err(err) = load_stream_on(&target_mpv, stream, base) {
                let _ = self.shared.set_slot_volume(old, base);
                return Err(err);
            }
            state.has_track[target] = true;
            state.active = target;
            state.duration[target] = 0.0;
            state.position[target] = 0.0;
            state.phase = Phase::ManualFade { old, start: Instant::now() };
            let _ = self.shared.set_slot_volume(old, base);
            let _ = self.shared.set_slot_volume(target, base);
            Ok(Some(generation))
        } else {
            let target = old_active;
            let target_mpv = self.shared.mpv(target);
            let _ = target_mpv.command("stop", &[]);
            state.has_track[target] = false;
            state.duration[target] = 0.0;
            state.position[target] = 0.0;
            load_stream_on(&target_mpv, stream, base)?;
            state.has_track[target] = true;
            state.active = target;
            state.phase = Phase::Idle;
            let _ = self.shared.set_slot_volume(target, base);
            Ok(None)
        }
    }

    /// Crossfades to a new track over `seconds`, then emits [`PlayerEvent::Switched`].
    pub fn crossfade_to(&self, stream: &Stream, seconds: f64) -> Result<()> {
        if !seconds.is_finite() || seconds <= 0.0 {
            return self.load(stream);
        }
        let timer = {
            let _dispatch = self.shared.dispatch.lock().unwrap();
            let mut state = self.shared.state.lock().unwrap();
            if !state.has_track[state.active] {
                self.load_locked(&mut state, stream)?;
                None
            } else {
                let from = state.active;
                let to = 1 - from;
                state.generation += 1;
                let generation = state.generation;
                let incoming = self.shared.mpv(to);
                let _ = incoming.command("stop", &[]);
                state.has_track[to] = false;
                state.duration[to] = 0.0;
                state.position[to] = 0.0;
                load_stream_on(&incoming, stream, 0.0)?;
                state.has_track[to] = true;
                state.active = from;
                state.phase = Phase::Crossfade { from, to, start: Instant::now(), duration: seconds };
                let base = base_volume(&state);
                let _ = self.shared.set_slot_volume(from, base);
                let _ = self.shared.set_slot_volume(to, 0.0);
                Some(generation)
            }
        };
        if let Some(generation) = timer {
            spawn_timer(Arc::clone(&self.shared), generation);
        }
        Ok(())
    }

    pub fn toggle_pause(&self) -> Result<()> {
        let _dispatch = self.shared.dispatch.lock().unwrap();
        let mut state = self.shared.state.lock().unwrap();
        state.paused = !state.paused;
        let paused = state.paused;
        let slots = self.shared.slots.get().expect("mpv slots are initialized");
        for (index, mpv) in slots.iter().enumerate() {
            if state.has_track[index] {
                mpv.set_property("pause", paused)?;
            }
        }
        Ok(())
    }

    pub fn seek(&self, seconds: f64) -> Result<()> {
        let _dispatch = self.shared.dispatch.lock().unwrap();
        let mut state = self.shared.state.lock().unwrap();
        let active = self.cancel_crossfade_locked(&mut state);
        self.shared.mpv(active).command("seek", &[&seconds.to_string(), "absolute"])?;
        Ok(())
    }

    pub fn seek_relative(&self, seconds: f64) -> Result<()> {
        let _dispatch = self.shared.dispatch.lock().unwrap();
        let mut state = self.shared.state.lock().unwrap();
        let active = self.cancel_crossfade_locked(&mut state);
        self.shared.mpv(active).command("seek", &[&seconds.to_string(), "relative"])?;
        Ok(())
    }

    fn cancel_crossfade_locked(&self, state: &mut State) -> usize {
        if let Phase::Crossfade { from, to, .. } = state.phase {
            let _ = self.shared.mpv(to).command("stop", &[]);
            state.has_track[to] = false;
            state.duration[to] = 0.0;
            state.position[to] = 0.0;
            state.active = from;
            state.phase = Phase::Idle;
            state.generation += 1;
            let _ = self.shared.set_slot_volume(from, base_volume(state));
        }
        state.active
    }

    pub fn set_volume(&self, percent: f64) -> Result<()> {
        let mut state = self.shared.state.lock().unwrap();
        state.user_volume = mpv_volume(percent);
        self.shared.apply_volumes(&state)
    }

    pub fn set_muted(&self, muted: bool) -> Result<()> {
        let mut state = self.shared.state.lock().unwrap();
        state.muted = muted;
        self.shared.apply_volumes(&state)
    }

    /// Active crossfade snapshot, if any.
    pub fn crossfade_snapshot(&self) -> Option<CrossfadeSnapshot> {
        let state = self.shared.state.lock().unwrap();
        let Phase::Crossfade { start, duration, .. } = state.phase else { return None };
        let progress = ((Instant::now() - start).as_secs_f64() / duration).clamp(0.0, 1.0);
        let (outgoing_gain, incoming_gain) = equal_power_gains(progress);
        let base = base_volume(&state);
        Some(CrossfadeSnapshot {
            active_slot: state.active,
            progress,
            outgoing_gain,
            incoming_gain,
            outgoing_volume: base * outgoing_gain,
            incoming_volume: base * incoming_gain,
        })
    }

    pub fn stop(&self) -> Result<()> {
        let _dispatch = self.shared.dispatch.lock().unwrap();
        let mut state = self.shared.state.lock().unwrap();
        state.generation += 1;
        state.phase = Phase::Idle;
        let slots = self.shared.slots.get().expect("mpv slots are initialized");
        for (index, mpv) in slots.iter().enumerate() {
            let _ = mpv.command("stop", &[]);
            state.has_track[index] = false;
            state.duration[index] = 0.0;
            state.position[index] = 0.0;
        }
        Ok(())
    }
}

fn base_volume(state: &State) -> f64 {
    if state.muted { 0.0 } else { mpv_volume(state.user_volume) }
}

fn create_slot(shared: &Arc<Shared>, slot: usize) -> Result<Arc<Mpv>> {
    let mpv = Mpv::with_initializer(|init| {
        init.set_option("video", "no")?;
        init.set_option("ytdl", "no")?;
        init.set_option("audio-display", "no")?;
        if let Some(path) = dirs::data_local_dir().map(|dir| dir.join("ytm").join(format!("mpv-{slot}.log"))) {
            init.set_option("log-file", path.to_string_lossy().as_ref())?;
        }
        init.set_option("msg-level", "all=warn")?;
        init.set_option("cache", "yes")?;
        init.set_option("demuxer-max-bytes", "64MiB")?;
        init.set_option("gapless-audio", "weak")?;
        init.set_option("audio-client-name", "ytm")?;
        Ok(())
    })?;
    mpv.disable_deprecated_events()?;
    mpv.observe_property("time-pos", Format::Double, POSITION)?;
    mpv.observe_property("duration", Format::Double, DURATION)?;
    mpv.observe_property("pause", Format::Flag, PAUSE)?;

    let mpv = Arc::new(mpv);
    let events = Arc::clone(&mpv);
    let shared = Arc::downgrade(shared);
    thread::Builder::new().name(format!("mpv-events-{slot}")).spawn(move || {
        loop {
            let Some(event) = events.wait_event(-1.0) else { continue };
            let event = match event {
                Ok(Event::Shutdown) => return,
                Ok(Event::PropertyChange { reply_userdata, change, .. }) => match (reply_userdata, change) {
                    (POSITION, PropertyData::Double(t)) => PlayerEvent::Position(t),
                    (DURATION, PropertyData::Double(d)) => PlayerEvent::Duration(d),
                    (PAUSE, PropertyData::Flag(p)) => PlayerEvent::Paused(p),
                    _ => continue,
                },
                Ok(Event::EndFile(mpv_end_file_reason::Eof)) => PlayerEvent::Ended,
                Ok(Event::EndFile(mpv_end_file_reason::Error)) => PlayerEvent::Failed,
                _ => continue,
            };
            if let Some(shared) = shared.upgrade() {
                raw_event(&shared, slot, event);
            }
        }
    })?;
    Ok(mpv)
}

fn load_stream_on(mpv: &Mpv, stream: &Stream, volume: f64) -> Result<()> {
    mpv.set_property("volume", mpv_volume(volume))?;
    mpv.set_property("user-agent", stream.user_agent.as_deref().unwrap_or_default())?;
    mpv.set_property("volume-gain", stream.gain_db)?;
    mpv.command("loadfile", &[&stream.url, "replace"])?;
    mpv.set_property("pause", false)?;
    Ok(())
}

fn raw_event(shared: &Arc<Shared>, slot: usize, event: PlayerEvent) {
    let _dispatch = shared.dispatch.lock().unwrap();
    let mut emit = Vec::new();
    {
        let mut state = shared.state.lock().unwrap();
        match event {
            PlayerEvent::Position(position) => {
                state.position[slot] = position;
                if slot == state.active {
                    emit.push(PlayerEvent::Position(position));
                }
            }
            PlayerEvent::Duration(duration) => {
                state.duration[slot] = duration;
                if slot == state.active {
                    emit.push(PlayerEvent::Duration(duration));
                }
            }
            PlayerEvent::Paused(paused) => {
                if slot == state.active {
                    state.paused = paused;
                    emit.push(PlayerEvent::Paused(paused));
                }
            }
            PlayerEvent::Ended => {
                if slot == state.active {
                    match state.phase {
                        Phase::Crossfade { .. } => finish_crossfade_locked(shared, &mut state, &mut emit),
                        Phase::ManualFade { .. } => {}
                        Phase::Idle => {
                            state.has_track[slot] = false;
                            let position = state.position[slot];
                            if ended_early(position, state.duration[slot]) {
                                emit.push(PlayerEvent::EndedEarly { position: position.max(0.0) });
                            } else {
                                emit.push(PlayerEvent::Ended);
                            }
                        }
                    }
                }
            }
            PlayerEvent::Failed => {
                if slot == state.active {
                    match state.phase {
                        Phase::Crossfade { .. } => finish_crossfade_locked(shared, &mut state, &mut emit),
                        Phase::ManualFade { .. } => {}
                        Phase::Idle => {
                            state.has_track[slot] = false;
                            emit.push(PlayerEvent::Failed);
                        }
                    }
                } else if matches!(state.phase, Phase::Crossfade { to, .. } if to == slot) {
                    cancel_crossfade_locked(shared, &mut state);
                }
            }
            PlayerEvent::Switched | PlayerEvent::EndedEarly { .. } => {}
        }
    }
    for event in emit {
        shared.emit(event);
    }
}

fn cancel_crossfade_locked(shared: &Shared, state: &mut State) {
    if let Phase::Crossfade { from, to, .. } = state.phase {
        let _ = shared.mpv(to).command("stop", &[]);
        state.has_track[to] = false;
        state.duration[to] = 0.0;
        state.position[to] = 0.0;
        state.active = from;
        state.phase = Phase::Idle;
        state.generation += 1;
        let _ = shared.set_slot_volume(from, base_volume(state));
    }
}

fn finish_crossfade_locked(shared: &Shared, state: &mut State, emit: &mut Vec<PlayerEvent>) {
    let Phase::Crossfade { from, to, .. } = state.phase else { return };
    let _ = shared.mpv(from).command("stop", &[]);
    state.has_track[from] = false;
    state.duration[from] = 0.0;
    state.position[from] = 0.0;
    state.active = to;
    state.phase = Phase::Idle;
    state.generation += 1;
    let _ = shared.set_slot_volume(to, base_volume(state));
    emit.push(PlayerEvent::Switched);
    if state.duration[to] > 0.0 {
        emit.push(PlayerEvent::Duration(state.duration[to]));
    }
    emit.push(PlayerEvent::Position(state.position[to].max(0.0)));
}

fn spawn_timer(shared: Arc<Shared>, generation: u64) {
    if let Err(err) = thread::Builder::new().name("ytm-crossfade-timer".into()).spawn(move || {
        run_timer(shared, generation);
    }) {
        eprintln!("ytm: could not start crossfade timer: {err}");
    }
}

fn run_timer(shared: Arc<Shared>, generation: u64) {
    loop {
        let start = {
            let state = shared.state.lock().unwrap();
            if state.generation != generation {
                return;
            }
            match state.phase {
                Phase::Crossfade { start, .. } | Phase::ManualFade { start, .. } => start,
                Phase::Idle => return,
            }
        };
        let elapsed = Instant::now().saturating_duration_since(start).as_secs_f64();
        let next_tick = (elapsed.max(0.0) * CROSSFADE_UPDATE_HZ).floor() as u64 + 1;
        let due = start + Duration::from_secs_f64(next_tick as f64 / CROSSFADE_UPDATE_HZ);
        let now = Instant::now();
        if due > now {
            thread::sleep(due - now);
        }
        let _dispatch = shared.dispatch.lock().unwrap();
        let mut state = shared.state.lock().unwrap();
        if state.generation != generation {
            return;
        }
        let mut emit = Vec::new();
        match state.phase {
            Phase::Crossfade { from, to, start, duration } => {
                let progress = ((Instant::now() - start).as_secs_f64() / duration).clamp(0.0, 1.0);
                if progress >= 1.0 {
                    finish_crossfade_locked(&shared, &mut state, &mut emit);
                } else {
                    let base = base_volume(&state);
                    let (out, incoming) = equal_power_gains(progress);
                    let _ = shared.set_slot_volume(from, base * out);
                    let _ = shared.set_slot_volume(to, base * incoming);
                }
            }
            Phase::ManualFade { old, start } => {
                let progress = ((Instant::now() - start).as_secs_f64() / MANUAL_FADE_SECONDS).clamp(0.0, 1.0);
                let base = base_volume(&state);
                if progress >= 1.0 {
                    let _ = shared.mpv(old).command("stop", &[]);
                    state.has_track[old] = false;
                    state.duration[old] = 0.0;
                    state.position[old] = 0.0;
                    state.phase = Phase::Idle;
                    state.generation += 1;
                } else {
                    let _ = shared.set_slot_volume(old, base * manual_fade_gain(progress));
                }
            }
            Phase::Idle => return,
        }
        drop(state);
        for event in emit {
            shared.emit(event);
        }
    }
}

/// mpv's soft-volume already applies a cubic curve, so the slider maps linearly.
fn mpv_volume(percent: f64) -> f64 {
    if percent.is_finite() { percent.clamp(0.0, 100.0) } else { 0.0 }
}

const EARLY_END_MARGIN: f64 = 3.0;

fn ended_early(position: f64, duration: f64) -> bool {
    duration.is_finite() && duration > 0.0 && position.is_finite() && duration - position > EARLY_END_MARGIN
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slider_maps_linearly_to_mpv_volume_and_clamps() {
        assert_eq!(mpv_volume(0.0), 0.0);
        assert_eq!(mpv_volume(35.0), 35.0);
        assert_eq!(mpv_volume(100.0), 100.0);
        assert_eq!(mpv_volume(-10.0), 0.0);
        assert_eq!(mpv_volume(150.0), 100.0);
        assert_eq!(mpv_volume(f64::NAN), 0.0);
    }

    #[test]
    fn detects_end_of_file_before_the_track_duration() {
        assert!(ended_early(10.0, 200.0));
        assert!(ended_early(-1.0, 200.0));
        assert!(!ended_early(197.5, 200.0));
        assert!(!ended_early(200.0, 200.0));
        assert!(!ended_early(10.0, 0.0));
        assert!(!ended_early(f64::NAN, 200.0));
        assert!(!ended_early(10.0, f64::NAN));
    }
}
