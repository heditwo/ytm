//! Discord Rich Presence over Discord's local IPC socket, so a profile shows what ytm plays.
//!
//! The service owns one background thread: it connects lazily when there is something to show,
//! reconnects with backoff, answers pings, coalesces updates, keeps the latest pending while
//! Discord's rate limit window is full, and clears the activity after a pause or on shutdown.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value, json};

use crate::model::{self, Track};

/// The Discord application "YouTube Music".
pub const CLIENT_ID: &str = "1584758671970406483";
const COVER_PX: u32 = 512;
const MAX_FRAME_LEN: usize = 1 << 20;
const MIN_RETRY: Duration = Duration::from_secs(1);
const MAX_RETRY: Duration = Duration::from_secs(15);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const PAUSE_CLEAR_DELAY: Duration = Duration::from_secs(10);
const RATE_LIMIT_MAX: usize = 5;
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(20);
const MAX_TEXT: usize = 128;
const MIN_TEXT: usize = 2;
const MAX_BUTTON_LABEL: usize = 32;
const MAX_URL: usize = 512;

const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;
const OP_CLOSE: u32 = 2;
const OP_PING: u32 = 3;
const OP_PONG: u32 = 4;

/// What Discord should show: the track, where it is and whether playback is paused.
#[derive(Debug, Clone, PartialEq)]
pub struct DiscordNowPlaying {
    pub track: Track,
    /// Seconds from the start of the track.
    pub position: f64,
    /// Seconds; 0 when not known yet.
    pub duration: f64,
    pub paused: bool,
}

#[derive(Debug)]
enum Event {
    Update(Option<DiscordNowPlaying>),
    Ready(u64),
    Closed(u64),
    Error(u64, String),
    Shutdown,
}

/// The background Discord Rich Presence service. Dropping it clears the activity.
pub struct DiscordPresence {
    tx: Sender<Event>,
    join: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for DiscordPresence {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DiscordPresence").finish_non_exhaustive()
    }
}

impl DiscordPresence {
    pub fn start() -> Self {
        Self::start_with_paths(candidate_paths())
    }

    fn start_with_paths(paths: Vec<PathBuf>) -> Self {
        let (tx, rx) = mpsc::channel();
        let thread_tx = tx.clone();
        let join =
            thread::Builder::new().name("ytm-discord-presence".into()).spawn(move || run(rx, thread_tx, paths)).ok();
        Self { tx, join }
    }

    /// Reports the current track, or `None` when playback stopped.
    pub fn set_now_playing(&self, now: Option<&DiscordNowPlaying>) {
        let _ = self.tx.send(Event::Update(now.cloned()));
    }

    pub fn clear(&self) {
        self.set_now_playing(None);
    }
}

impl Drop for DiscordPresence {
    fn drop(&mut self) {
        let _ = self.tx.send(Event::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

fn run(rx: Receiver<Event>, tx: Sender<Event>, paths: Vec<PathBuf>) {
    let mut desired: Option<DiscordNowPlaying> = None;
    let mut visible: Option<DiscordNowPlaying> = None;
    let mut pause_deadline: Option<Instant> = None;
    let mut conn: Option<Connection> = None;
    let mut current_id: Option<u64> = None;
    let mut ready = false;
    let mut next_id = 0u64;
    let mut handshake_deadline: Option<Instant> = None;
    let mut retry_at = Instant::now();
    let mut retry_delay = MIN_RETRY;
    let mut logged_failure = false;
    let mut limiter = RateLimiter::new(RATE_LIMIT_MAX, RATE_LIMIT_WINDOW);
    let mut nonce = 0u64;

    loop {
        let now = Instant::now();
        let wanted = wanted_presence(&desired, &visible, pause_deadline, now);
        let needs_connection = wanted.is_some() || visible.is_some();
        let mut wake: Option<Instant> = None;

        if conn.is_none() && needs_connection {
            if now >= retry_at {
                next_id += 1;
                match Connection::open(&paths, next_id, tx.clone()) {
                    Ok(opened) => match opened.send(OP_HANDSHAKE, &json!({ "v": 1, "client_id": CLIENT_ID })) {
                        Ok(()) => {
                            current_id = Some(next_id);
                            conn = Some(opened);
                            ready = false;
                            handshake_deadline = Some(now + HANDSHAKE_TIMEOUT);
                        }
                        Err(err) => {
                            warn_once(&mut logged_failure, &format!("Discord presence handshake failed: {err}"));
                            schedule_retry(&mut retry_at, &mut retry_delay, now);
                        }
                    },
                    Err(err) => {
                        warn_once(&mut logged_failure, &format!("Discord presence is waiting for Discord: {err}"));
                        schedule_retry(&mut retry_at, &mut retry_delay, now);
                    }
                }
            } else {
                wake = Some(retry_at);
            }
        }

        if let Some(deadline) = handshake_deadline {
            if now >= deadline {
                warn_once(&mut logged_failure, "Discord presence handshake timed out");
                disconnect(&mut conn, &mut current_id, &mut ready, &mut visible, &mut handshake_deadline);
                schedule_retry(&mut retry_at, &mut retry_delay, now);
            } else {
                wake = earliest(wake, deadline);
            }
        }

        if let Some(deadline) = pause_deadline
            && deadline > now
        {
            wake = earliest(wake, deadline);
        }

        let wanted = wanted_presence(&desired, &visible, pause_deadline, now);
        if ready && wanted != visible {
            match limiter.delay(now) {
                Some(wait) => wake = earliest(wake, now + wait),
                None => {
                    let activity = wanted.as_ref().map(|now| build_activity(now, epoch_ms()));
                    let frame = set_activity_value(activity, &make_nonce(nonce));
                    nonce = nonce.wrapping_add(1);
                    let sent = conn.as_ref().map_or(Ok(()), |conn| conn.send(OP_FRAME, &frame));
                    match sent {
                        Ok(()) => {
                            limiter.record(now);
                            visible = wanted;
                        }
                        Err(err) => {
                            warn_once(&mut logged_failure, &format!("Discord presence send failed: {err}"));
                            disconnect(&mut conn, &mut current_id, &mut ready, &mut visible, &mut handshake_deadline);
                            schedule_retry(&mut retry_at, &mut retry_delay, now);
                        }
                    }
                }
            }
        }

        let wait = wake.map_or(Duration::from_secs(3600), |at| at.saturating_duration_since(now));
        let mut received = match rx.recv_timeout(wait) {
            Ok(event) => Some(event),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
        while let Some(event) = received {
            if !apply_event(
                event,
                &mut desired,
                &mut pause_deadline,
                &mut visible,
                &mut conn,
                &mut current_id,
                &mut ready,
                &mut handshake_deadline,
                &mut retry_at,
                &mut retry_delay,
                &mut logged_failure,
                &mut nonce,
            ) {
                return;
            }
            received = rx.try_recv().ok();
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_event(
    event: Event,
    desired: &mut Option<DiscordNowPlaying>,
    pause_deadline: &mut Option<Instant>,
    visible: &mut Option<DiscordNowPlaying>,
    conn: &mut Option<Connection>,
    current_id: &mut Option<u64>,
    ready: &mut bool,
    handshake_deadline: &mut Option<Instant>,
    retry_at: &mut Instant,
    retry_delay: &mut Duration,
    logged_failure: &mut bool,
    nonce: &mut u64,
) -> bool {
    match event {
        Event::Update(next) => {
            let now = Instant::now();
            update_schedule(desired, pause_deadline, visible, next, now);
            if conn.is_none() {
                *retry_at = (*retry_at).min(now + MIN_RETRY);
            }
        }
        Event::Ready(id) if Some(id) == *current_id => {
            *ready = true;
            *handshake_deadline = None;
            *retry_delay = MIN_RETRY;
            *logged_failure = false;
        }
        Event::Closed(id) if Some(id) == *current_id => {
            disconnect(conn, current_id, ready, visible, handshake_deadline);
            schedule_retry(retry_at, retry_delay, Instant::now());
        }
        Event::Error(id, message) if Some(id) == *current_id => {
            warn_once(logged_failure, &format!("Discord presence: {message}"));
        }
        Event::Shutdown => {
            if *ready && let Some(conn) = conn.as_ref() {
                let frame = set_activity_value(None, &make_nonce(*nonce));
                let _ = conn.send(OP_FRAME, &frame);
            }
            return false;
        }
        _ => {}
    }
    true
}

fn disconnect(
    conn: &mut Option<Connection>,
    current_id: &mut Option<u64>,
    ready: &mut bool,
    visible: &mut Option<DiscordNowPlaying>,
    handshake_deadline: &mut Option<Instant>,
) {
    *conn = None;
    *current_id = None;
    *ready = false;
    *visible = None;
    *handshake_deadline = None;
}

fn schedule_retry(retry_at: &mut Instant, retry_delay: &mut Duration, now: Instant) {
    *retry_at = now + *retry_delay;
    *retry_delay = (*retry_delay * 2).min(MAX_RETRY);
}

fn warn_once(logged: &mut bool, message: &str) {
    if !*logged {
        *logged = true;
        eprintln!("ytm: {message}");
    }
}

fn earliest(a: Option<Instant>, b: Instant) -> Option<Instant> {
    Some(a.map_or(b, |a| a.min(b)))
}

/// Applies a new app update, starting the pause-clear timer when playing turns paused.
fn update_schedule(
    desired: &mut Option<DiscordNowPlaying>,
    pause_deadline: &mut Option<Instant>,
    visible: &Option<DiscordNowPlaying>,
    next: Option<DiscordNowPlaying>,
    now: Instant,
) {
    let was_paused_same_track = match (&*desired, &next) {
        (Some(old), Some(new)) => old.paused && new.paused && old.track.id == new.track.id,
        _ => false,
    };
    match &next {
        Some(new) if new.paused => {
            if was_paused_same_track {
                // Keep the existing deadline while paused.
            } else if visible.as_ref().is_some_and(|shown| shown.track.id == new.track.id) {
                *pause_deadline = Some(now + PAUSE_CLEAR_DELAY);
            } else {
                *pause_deadline = None;
            }
        }
        _ => *pause_deadline = None,
    }
    *desired = next;
}

/// The activity that should be visible now. While paused, the current activity stays up for the
/// grace period and then clears, as Spotify does.
fn wanted_presence(
    desired: &Option<DiscordNowPlaying>,
    visible: &Option<DiscordNowPlaying>,
    pause_deadline: Option<Instant>,
    now: Instant,
) -> Option<DiscordNowPlaying> {
    match desired {
        None => None,
        Some(now_playing) if !now_playing.paused => Some(now_playing.clone()),
        Some(now_playing) => {
            let keep = pause_deadline.is_some_and(|deadline| now < deadline)
                && visible.as_ref().is_some_and(|shown| shown.track.id == now_playing.track.id);
            keep.then(|| visible.clone()).flatten()
        }
    }
}

struct RateLimiter {
    max: usize,
    window: Duration,
    sent: VecDeque<Instant>,
}

impl RateLimiter {
    fn new(max: usize, window: Duration) -> Self {
        Self { max, window, sent: VecDeque::new() }
    }

    /// How long to wait before the next send is allowed, or `None` when it is allowed now.
    fn delay(&self, now: Instant) -> Option<Duration> {
        let active: Vec<Instant> = self.sent.iter().copied().filter(|sent| now < *sent + self.window).collect();
        if active.len() < self.max { None } else { Some((active[0] + self.window).saturating_duration_since(now)) }
    }

    fn record(&mut self, now: Instant) {
        while self.sent.front().is_some_and(|sent| now >= *sent + self.window) {
            self.sent.pop_front();
        }
        self.sent.push_back(now);
    }
}

fn epoch_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn set_activity_value(activity: Option<Value>, nonce: &str) -> Value {
    json!({
        "cmd": "SET_ACTIVITY",
        "args": { "pid": std::process::id(), "activity": activity },
        "nonce": nonce,
    })
}

fn make_nonce(counter: u64) -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos() as u64);
    format!("{:x}-{:x}-{:x}", std::process::id(), counter, nanos)
}

/// Builds the Discord activity JSON for a playing track, from the shared wall clock `now_ms`.
fn build_activity(now: &DiscordNowPlaying, now_ms: u64) -> Value {
    let track = &now.track;
    let watch_url = truncate_url(&format!("https://music.youtube.com/watch?v={}", track.id));
    let title = fit_text(&track.title, MIN_TEXT, MAX_TEXT);
    let artists = fit_text(&track.artists, MIN_TEXT, MAX_TEXT);

    let mut assets = Map::new();
    assets.insert("small_image".into(), json!("ytm"));
    assets.insert("small_text".into(), json!("YouTube Music"));
    if let Some(cover) = track.cover.as_deref() {
        let cover = model::resize_googleusercontent_px(cover, COVER_PX);
        assets.insert("large_image".into(), json!(truncate_url(&cover)));
    }
    let large_text = track.album.as_deref().unwrap_or(&track.title);
    assets.insert("large_text".into(), json!(fit_text(large_text, MIN_TEXT, MAX_TEXT)));
    if let Some(album_id) = track.album_id.as_deref() {
        let album_url = format!("https://music.youtube.com/playlist?list={album_id}");
        assets.insert("large_url".into(), json!(truncate_url(&album_url)));
    }

    let mut activity = Map::new();
    activity.insert("type".into(), json!(2));
    activity.insert("status_display_type".into(), json!(2));
    activity.insert("details".into(), json!(title));
    activity.insert("details_url".into(), json!(watch_url));
    activity.insert("state".into(), json!(artists));
    if let Some(artist_id) = track.artist_links.first().and_then(|artist| artist.id.as_deref()) {
        let artist_url = format!("https://music.youtube.com/channel/{artist_id}");
        activity.insert("state_url".into(), json!(truncate_url(&artist_url)));
    }
    activity.insert("timestamps".into(), timestamps_ms(now, now_ms));
    activity.insert("assets".into(), Value::Object(assets));
    activity.insert(
        "buttons".into(),
        json!([{ "label": fit_text("Listen on YouTube Music", 1, MAX_BUTTON_LABEL), "url": watch_url }]),
    );
    Value::Object(activity)
}

fn timestamps_ms(now: &DiscordNowPlaying, now_ms: u64) -> Value {
    let duration_ms = file_seconds(now.duration, 0);
    let position_ms = file_seconds(now.position, 0).min(duration_ms.max(0));
    let start = i64::try_from(now_ms).unwrap_or(i64::MAX).saturating_sub(position_ms);
    let mut timestamps = Map::new();
    timestamps.insert("start".into(), json!(start));
    if duration_ms > 0 {
        timestamps.insert("end".into(), json!(start.saturating_add(duration_ms)));
    }
    Value::Object(timestamps)
}

fn file_seconds(seconds: f64, fallback: i64) -> i64 {
    if seconds.is_finite() && seconds > 0.0 { (seconds * 1000.0).round() as i64 } else { fallback }
}

/// Fits text into Discord's length limits: pads short strings to `min` characters and truncates
/// long ones on character boundaries.
fn fit_text(text: &str, min: usize, max: usize) -> String {
    let mut fitted: String = text.trim().chars().take(max).collect();
    while fitted.chars().count() < min {
        fitted.push(' ');
    }
    fitted
}

fn truncate_url(url: &str) -> String {
    url.chars().take(MAX_URL).collect()
}

fn encode_frame(op: u32, payload: &[u8]) -> Vec<u8> {
    let mut frame = Vec::with_capacity(8 + payload.len());
    frame.extend_from_slice(&op.to_le_bytes());
    frame.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload);
    frame
}

fn encode_json_frame(op: u32, value: &Value) -> io::Result<Vec<u8>> {
    let payload = serde_json::to_vec(value).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
    Ok(encode_frame(op, &payload))
}

/// Takes the first complete frame from `buffer`, if one is ready.
fn take_frame(buffer: &mut Vec<u8>) -> Option<(u32, Vec<u8>)> {
    if buffer.len() < 8 {
        return None;
    }
    let op = u32::from_le_bytes(buffer[0..4].try_into().ok()?);
    let len = u32::from_le_bytes(buffer[4..8].try_into().ok()?) as usize;
    if len > MAX_FRAME_LEN || buffer.len() < 8 + len {
        return None;
    }
    let payload = buffer[8..8 + len].to_vec();
    buffer.drain(..8 + len);
    Some((op, payload))
}

fn frame_too_large(buffer: &[u8]) -> bool {
    buffer.len() >= 8 && u32::from_le_bytes(buffer[4..8].try_into().unwrap_or([0; 4])) as usize > MAX_FRAME_LEN
}

fn candidate_paths() -> Vec<PathBuf> {
    #[cfg(unix)]
    {
        use std::env;
        let mut dirs = Vec::new();
        if let Some(runtime) = env::var_os("XDG_RUNTIME_DIR") {
            let runtime = PathBuf::from(runtime);
            dirs.push(runtime.clone());
            dirs.push(runtime.join("app/com.discordapp.Discord"));
            dirs.push(runtime.join(".flatpak/dev.vencord.Vesktop/xdg-run"));
            dirs.push(runtime.join("snap.discord"));
        }
        if let Some(tmp) = env::var_os("TMPDIR") {
            dirs.push(PathBuf::from(tmp));
        }
        dirs.push(PathBuf::from("/tmp"));
        paths_in(&dirs)
    }
    #[cfg(windows)]
    {
        (0..10).map(|i| PathBuf::from(format!(r"\\.\pipe\discord-ipc-{i}"))).collect()
    }
    #[cfg(not(any(unix, windows)))]
    {
        Vec::new()
    }
}

#[cfg_attr(not(unix), allow(dead_code))]
fn paths_in(dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    for dir in dirs {
        for i in 0..10 {
            let path = dir.join(format!("discord-ipc-{i}"));
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
    }
    paths
}

#[cfg(unix)]
fn current_uid() -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    if let Ok(meta) = std::fs::metadata("/proc/self") {
        return Some(meta.uid());
    }
    let output = std::process::Command::new("id").arg("-u").output().ok()?;
    std::str::from_utf8(&output.stdout).ok()?.trim().parse().ok()
}

#[cfg(unix)]
fn is_trusted_ipc_socket(meta: &std::fs::Metadata, uid: u32) -> bool {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    meta.file_type().is_socket() && meta.uid() == uid
}

#[cfg(unix)]
type RawStream = std::os::unix::net::UnixStream;
#[cfg(windows)]
type RawStream = std::fs::File;

struct IpcStream(RawStream);

impl IpcStream {
    fn open_candidates(paths: &[PathBuf]) -> io::Result<Self> {
        let mut last_err = io::Error::new(io::ErrorKind::NotFound, "no Discord IPC socket found");
        for path in paths {
            match Self::open(path) {
                Ok(stream) => return Ok(stream),
                Err(err) => last_err = err,
            }
        }
        Err(last_err)
    }

    #[cfg(unix)]
    fn open(path: &Path) -> io::Result<Self> {
        let meta = std::fs::symlink_metadata(path)?;
        let uid = current_uid()
            .ok_or_else(|| io::Error::new(io::ErrorKind::PermissionDenied, "cannot determine current user"))?;
        if !is_trusted_ipc_socket(&meta, uid) {
            return Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "ignoring Discord IPC socket not owned by the current user",
            ));
        }
        let stream = RawStream::connect(path)?;
        stream.set_read_timeout(None)?;
        stream.set_write_timeout(Some(Duration::from_secs(5)))?;
        Ok(Self(stream))
    }

    /// Overlapped, because a reader thread blocks in `ReadFile` for Discord's next message, and
    /// Windows queues every other call on a synchronous handle behind it, so the handshake and
    /// later updates would never be written.
    #[cfg(windows)]
    fn open(path: &Path) -> io::Result<Self> {
        use std::os::windows::fs::OpenOptionsExt;
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OVERLAPPED)
            .open(path)?;
        Ok(Self(file))
    }

    fn try_clone(&self) -> io::Result<Self> {
        Ok(Self(self.0.try_clone()?))
    }

    fn shutdown(&self) {
        #[cfg(unix)]
        {
            use std::net::Shutdown;
            let _ = self.0.shutdown(Shutdown::Both);
        }
    }
}

impl Read for IpcStream {
    #[cfg(unix)]
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.0.read(buf)
    }

    #[cfg(windows)]
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        overlapped::transfer(&self.0, buf.as_mut_ptr(), buf.len(), true)
    }
}

impl Write for IpcStream {
    #[cfg(unix)]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    #[cfg(windows)]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        overlapped::transfer(&self.0, buf.as_ptr().cast_mut(), buf.len(), false)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod overlapped {
    use std::io;
    use std::os::windows::io::AsRawHandle;

    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_BROKEN_PIPE, ERROR_IO_PENDING, GetLastError};
    use windows_sys::Win32::Storage::FileSystem::{ReadFile, WriteFile};
    use windows_sys::Win32::System::IO::{GetOverlappedResult, OVERLAPPED};
    use windows_sys::Win32::System::Threading::CreateEventW;

    /// One overlapped read or write on `file`, waiting for it to finish.
    pub(super) fn transfer(file: &std::fs::File, buf: *mut u8, len: usize, read: bool) -> io::Result<usize> {
        let handle = file.as_raw_handle();
        let len = u32::try_from(len).unwrap_or(u32::MAX);
        // SAFETY: the event and OVERLAPPED live until GetOverlappedResult has waited for the
        // operation, and `buf` is valid for `len` bytes for the whole call.
        unsafe {
            let event = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            if event.is_null() {
                return Err(io::Error::last_os_error());
            }
            let mut overlapped: OVERLAPPED = std::mem::zeroed();
            overlapped.hEvent = event;
            let started = if read {
                ReadFile(handle, buf, len, std::ptr::null_mut(), &mut overlapped)
            } else {
                WriteFile(handle, buf, len, std::ptr::null_mut(), &mut overlapped)
            };
            let result = if started == 0 && GetLastError() != ERROR_IO_PENDING {
                Err(io::Error::last_os_error())
            } else {
                let mut done = 0u32;
                if GetOverlappedResult(handle, &overlapped, &mut done, 1) == 0 {
                    Err(io::Error::last_os_error())
                } else {
                    Ok(done as usize)
                }
            };
            CloseHandle(event);
            match result {
                Err(err) if read && err.raw_os_error() == Some(ERROR_BROKEN_PIPE as i32) => Ok(0),
                other => other,
            }
        }
    }
}

struct Connection {
    writer: Arc<Mutex<IpcStream>>,
}

impl Connection {
    fn open(paths: &[PathBuf], id: u64, events: Sender<Event>) -> io::Result<Self> {
        let stream = IpcStream::open_candidates(paths)?;
        let mut reader = stream.try_clone()?;
        let writer = Arc::new(Mutex::new(stream));
        let pong_writer = Arc::clone(&writer);
        thread::Builder::new()
            .name("ytm-discord-ipc".into())
            .spawn(move || reader_loop(&mut reader, pong_writer, id, events))?;
        Ok(Self { writer })
    }

    fn send(&self, op: u32, value: &Value) -> io::Result<()> {
        let frame = encode_json_frame(op, value)?;
        let mut writer = self.writer.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        writer.write_all(&frame)?;
        writer.flush()
    }
}

impl Drop for Connection {
    fn drop(&mut self) {
        if let Ok(writer) = self.writer.lock() {
            writer.shutdown();
        }
    }
}

fn reader_loop(reader: &mut IpcStream, writer: Arc<Mutex<IpcStream>>, id: u64, events: Sender<Event>) {
    let mut buffer = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match reader.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                buffer.extend_from_slice(&chunk[..n]);
                if frame_too_large(&buffer) {
                    break;
                }
                while let Some((op, payload)) = take_frame(&mut buffer) {
                    if let Some(event) = handle_ipc_frame(op, &payload, id, &writer)
                        && events.send(event).is_err()
                    {
                        return;
                    }
                }
            }
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        }
    }
    let _ = events.send(Event::Closed(id));
}

fn handle_ipc_frame(op: u32, payload: &[u8], id: u64, writer: &Arc<Mutex<IpcStream>>) -> Option<Event> {
    match op {
        OP_PING => {
            let frame = encode_frame(OP_PONG, payload);
            if let Ok(mut writer) = writer.lock() {
                let _ = writer.write_all(&frame);
                let _ = writer.flush();
            }
            None
        }
        OP_CLOSE => Some(Event::Closed(id)),
        OP_FRAME => {
            let value: Value = serde_json::from_slice(payload).ok()?;
            match value.get("evt").and_then(Value::as_str) {
                Some("READY") => Some(Event::Ready(id)),
                Some("ERROR") => {
                    let message = value
                        .pointer("/data/message")
                        .and_then(Value::as_str)
                        .unwrap_or("Discord rejected a presence update");
                    Some(Event::Error(id, message.to_owned()))
                }
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::ArtistLink;

    fn sample_track() -> Track {
        Track {
            id: "5NV6Rdv1a3I".into(),
            title: "Get Lucky (feat. Pharrell Williams)".into(),
            artists: "Daft Punk, Pharrell Williams, Nile Rodgers".into(),
            artist_links: vec![
                ArtistLink { id: Some("UC_kK4JcZxpktwTYnyikJTjA".into()), name: "Daft Punk".into() },
                ArtistLink { id: Some("UC_pharrell".into()), name: "Pharrell Williams".into() },
            ],
            album: Some("Random Access Memories".into()),
            album_id: Some("MPREb_ram".into()),
            duration: Some(369),
            cover: Some("https://lh3.googleusercontent.com/cover=w160-h160-l90-rj".into()),
        }
    }

    fn sample_presence(paused: bool) -> DiscordNowPlaying {
        DiscordNowPlaying { track: sample_track(), position: 12.5, duration: 369.0, paused }
    }

    #[test]
    fn frames_encode_and_decode_with_little_endian_header() {
        let payload = br#"{"v":1,"client_id":"1584758671970406483"}"#;
        let frame = encode_frame(OP_HANDSHAKE, payload);
        assert_eq!(&frame[0..4], &0u32.to_le_bytes());
        assert_eq!(&frame[4..8], &(payload.len() as u32).to_le_bytes());
        assert_eq!(&frame[8..], payload);

        let mut buffer = Vec::new();
        buffer.extend_from_slice(&encode_frame(OP_PING, br#"{"nonce":"a"}"#));
        buffer.extend_from_slice(&encode_frame(OP_FRAME, b"{}"));
        assert_eq!(take_frame(&mut buffer), Some((OP_PING, br#"{"nonce":"a"}"#.to_vec())));
        assert_eq!(take_frame(&mut buffer), Some((OP_FRAME, b"{}".to_vec())));
        assert_eq!(take_frame(&mut buffer), None);
        assert!(buffer.is_empty());
    }

    #[test]
    fn partial_frames_wait_for_more_bytes() {
        let frame = encode_frame(OP_FRAME, br#"{"cmd":"DISPATCH"}"#);
        let mut buffer = frame[..5].to_vec();
        assert_eq!(take_frame(&mut buffer), None);
        buffer.extend_from_slice(&frame[5..11]);
        assert_eq!(take_frame(&mut buffer), None);
        buffer.extend_from_slice(&frame[11..]);
        let (op, payload) = take_frame(&mut buffer).unwrap();
        assert_eq!(op, OP_FRAME);
        assert_eq!(payload, br#"{"cmd":"DISPATCH"}"#);
    }

    #[test]
    fn oversized_frames_are_rejected() {
        let mut buffer = Vec::new();
        buffer.extend_from_slice(&OP_FRAME.to_le_bytes());
        buffer.extend_from_slice(&((MAX_FRAME_LEN as u32) + 1).to_le_bytes());
        assert!(frame_too_large(&buffer));
        assert_eq!(take_frame(&mut buffer), None);
    }

    #[test]
    fn activity_matches_a_listening_presence() {
        let now = sample_presence(false);
        let now_ms = 1_700_000_000_000u64;
        let activity = build_activity(&now, now_ms);
        assert_eq!(activity["type"], 2);
        assert_eq!(activity["status_display_type"], 2);
        assert_eq!(activity["details"], "Get Lucky (feat. Pharrell Williams)");
        assert_eq!(activity["details_url"], "https://music.youtube.com/watch?v=5NV6Rdv1a3I");
        assert_eq!(activity["state"], "Daft Punk, Pharrell Williams, Nile Rodgers");
        assert_eq!(activity["state_url"], "https://music.youtube.com/channel/UC_kK4JcZxpktwTYnyikJTjA");
        assert_eq!(activity["timestamps"]["start"], 1_699_999_987_500i64);
        assert_eq!(activity["timestamps"]["end"], 1_700_000_356_500i64);
        assert_eq!(activity["assets"]["large_image"], "https://lh3.googleusercontent.com/cover=w512-h512-l90-rj");
        assert_eq!(activity["assets"]["large_text"], "Random Access Memories");
        assert_eq!(activity["assets"]["large_url"], "https://music.youtube.com/playlist?list=MPREb_ram");
        assert_eq!(activity["assets"]["small_image"], "ytm");
        assert_eq!(activity["assets"]["small_text"], "YouTube Music");
        assert_eq!(activity["buttons"][0]["label"], "Listen on YouTube Music");
        assert_eq!(activity["buttons"][0]["url"], "https://music.youtube.com/watch?v=5NV6Rdv1a3I");
    }

    #[test]
    fn activity_pads_short_text_and_truncates_long_text_on_char_boundaries() {
        assert_eq!(fit_text("x", 2, 128), "x ");
        assert_eq!(fit_text("", 2, 128), "  ");
        assert_eq!(fit_text("  éé  ", 2, 128), "éé");
        let long = "é".repeat(200);
        let fitted = fit_text(&long, 2, MAX_TEXT);
        assert_eq!(fitted.chars().count(), MAX_TEXT);
        assert!(fitted.chars().all(|c| c == 'é'));

        let mut track = sample_track();
        track.title = "A".into();
        track.artists = "é".repeat(200);
        track.album = Some("B".into());
        track.album_id = None;
        track.artist_links.clear();
        track.cover = None;
        let activity = build_activity(&DiscordNowPlaying { track, position: 0.0, duration: 0.0, paused: false }, 1_000);
        assert_eq!(activity["details"], "A ");
        assert_eq!(activity["state"].as_str().unwrap().chars().count(), MAX_TEXT);
        assert_eq!(activity["assets"]["small_text"], "YouTube Music");
        assert!(activity.get("state_url").is_none());
        assert!(activity["assets"].get("large_image").is_none());
        assert!(activity["assets"].get("large_url").is_none());
        assert_eq!(activity["timestamps"], json!({ "start": 1_000 }));
    }

    #[test]
    fn pause_keeps_the_activity_for_ten_seconds_then_clears() {
        let t0 = Instant::now();
        let playing = sample_presence(false);
        let paused = sample_presence(true);
        let mut desired = Some(playing.clone());
        let mut deadline = None;
        let visible = Some(playing.clone());

        update_schedule(&mut desired, &mut deadline, &visible, Some(paused.clone()), t0);
        assert_eq!(deadline, Some(t0 + Duration::from_secs(10)));
        assert_eq!(wanted_presence(&desired, &visible, deadline, t0 + Duration::from_secs(9)), visible);
        assert_eq!(wanted_presence(&desired, &visible, deadline, t0 + Duration::from_secs(10)), None);

        let mut resumed = paused.clone();
        resumed.paused = false;
        update_schedule(&mut desired, &mut deadline, &visible, Some(resumed.clone()), t0 + Duration::from_secs(5));
        assert_eq!(deadline, None);
        assert_eq!(wanted_presence(&desired, &visible, deadline, t0 + Duration::from_secs(5)), Some(resumed));
    }

    #[test]
    fn stopping_or_switching_track_clears_immediately() {
        let t0 = Instant::now();
        let playing = sample_presence(false);
        let mut desired = Some(playing.clone());
        let mut deadline = None;
        update_schedule(&mut desired, &mut deadline, &Some(playing.clone()), None, t0);
        assert_eq!(wanted_presence(&desired, &Some(playing.clone()), deadline, t0), None);

        let mut other = sample_track();
        other.id = "other".into();
        let paused_other = DiscordNowPlaying { track: other, position: 0.0, duration: 100.0, paused: true };
        let mut desired = Some(playing.clone());
        let mut deadline = None;
        update_schedule(&mut desired, &mut deadline, &Some(playing.clone()), Some(paused_other), t0);
        assert_eq!(deadline, None);
        assert_eq!(wanted_presence(&desired, &Some(playing), deadline, t0), None);
    }

    #[test]
    fn rate_limit_waits_until_the_oldest_send_leaves_the_window() {
        let t0 = Instant::now();
        let mut limiter = RateLimiter::new(5, Duration::from_secs(20));
        for i in 0..5 {
            assert_eq!(limiter.delay(t0 + Duration::from_secs(i)), None);
            limiter.record(t0 + Duration::from_secs(i));
        }
        assert_eq!(limiter.delay(t0 + Duration::from_secs(5)), Some(Duration::from_secs(15)));
        assert_eq!(limiter.delay(t0 + Duration::from_secs(19)), Some(Duration::from_secs(1)));
        assert_eq!(limiter.delay(t0 + Duration::from_secs(20)), None);
        assert_eq!(limiter.delay(t0 + Duration::from_secs(21)), None);
        limiter.record(t0 + Duration::from_secs(21));
        assert_eq!(limiter.delay(t0 + Duration::from_secs(22)), None);
    }

    #[test]
    fn updates_arriving_while_blocked_coalesce_to_the_latest() {
        let t0 = Instant::now();
        let mut limiter = RateLimiter::new(1, Duration::from_secs(20));
        limiter.record(t0);
        let mut pending: Option<Option<DiscordNowPlaying>> = None;
        let wait = limiter.delay(t0 + Duration::from_secs(1)).unwrap();
        assert_eq!(wait, Duration::from_secs(19));

        let mut first = sample_track();
        first.id = "first".into();
        let mut last = sample_track();
        last.id = "last".into();
        for track in [first, last.clone(), last.clone()] {
            pending = Some(Some(DiscordNowPlaying { track, position: 3.0, duration: 200.0, paused: false }));
        }
        let latest = pending.take().unwrap().unwrap();
        assert_eq!(latest.track.id, "last");
        assert_eq!(limiter.delay(t0 + Duration::from_secs(19)), Some(Duration::from_secs(1)));
        assert!(limiter.delay(t0 + Duration::from_secs(20)).is_none());
    }

    #[cfg(unix)]
    fn read_frame_blocking(stream: &mut std::os::unix::net::UnixStream, buffer: &mut Vec<u8>) -> (u32, Vec<u8>) {
        let mut chunk = [0u8; 4096];
        loop {
            if let Some(frame) = take_frame(buffer) {
                return frame;
            }
            let n = stream.read(&mut chunk).expect("read from client");
            assert!(n > 0, "client closed unexpectedly");
            buffer.extend_from_slice(&chunk[..n]);
        }
    }

    #[cfg(unix)]
    fn write_json(stream: &mut std::os::unix::net::UnixStream, op: u32, value: &Value) {
        let frame = encode_json_frame(op, value).unwrap();
        stream.write_all(&frame).unwrap();
        stream.flush().unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn service_handshakes_sets_activity_answers_ping_and_clears() {
        use std::os::unix::net::UnixListener;

        let dir = std::env::temp_dir().join(format!("ytm-discord-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let socket = dir.join("discord-ipc-0");
        let listener = UnixListener::bind(&socket).unwrap();
        let (activity_tx, activity_rx) = mpsc::channel();
        let (cleared_tx, cleared_rx) = mpsc::channel();

        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut buffer = Vec::new();
            let (op, payload) = read_frame_blocking(&mut stream, &mut buffer);
            assert_eq!(op, OP_HANDSHAKE);
            let handshake: Value = serde_json::from_slice(&payload).unwrap();
            assert_eq!(handshake["v"], 1);
            assert_eq!(handshake["client_id"], CLIENT_ID);
            write_json(&mut stream, OP_FRAME, &json!({ "cmd": "DISPATCH", "evt": "READY", "data": { "v": 1 } }));

            let ping = br#"{"nonce":"ping-1"}"#;
            stream.write_all(&encode_frame(OP_PING, ping)).unwrap();
            stream.flush().unwrap();

            let mut got_pong = false;
            let mut sent_activity = false;
            let mut sent_clear = false;
            while !(got_pong && sent_activity && sent_clear) {
                let (op, payload) = read_frame_blocking(&mut stream, &mut buffer);
                match op {
                    OP_PONG => {
                        assert_eq!(payload, ping);
                        got_pong = true;
                    }
                    OP_FRAME => {
                        let value: Value = serde_json::from_slice(&payload).unwrap();
                        assert_eq!(value["cmd"], "SET_ACTIVITY");
                        assert_eq!(value["args"]["pid"], std::process::id());
                        if value["args"]["activity"].is_null() {
                            cleared_tx.send(value.clone()).unwrap();
                            sent_clear = true;
                        } else {
                            write_json(
                                &mut stream,
                                OP_FRAME,
                                &json!({
                                    "cmd": "SET_ACTIVITY", "evt": null,
                                    "data": value["args"]["activity"], "nonce": value["nonce"],
                                }),
                            );
                            activity_tx.send(value).unwrap();
                            sent_activity = true;
                        }
                    }
                    _ => {}
                }
            }
        });

        let presence = DiscordPresence::start_with_paths(vec![socket.clone()]);
        presence.set_now_playing(Some(&sample_presence(false)));

        let set = activity_rx.recv_timeout(Duration::from_secs(5)).expect("set activity frame");
        assert_eq!(set["args"]["activity"]["type"], 2);
        assert_eq!(set["args"]["activity"]["details"], "Get Lucky (feat. Pharrell Williams)");
        assert_eq!(set["args"]["activity"]["assets"]["small_image"], "ytm");
        assert!(!set["nonce"].as_str().unwrap().is_empty());

        presence.clear();
        let cleared = cleared_rx.recv_timeout(Duration::from_secs(5)).expect("clear frame");
        assert!(cleared["args"]["activity"].is_null());

        drop(presence);
        server.join().unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    #[cfg(unix)]
    fn ipc_only_connects_to_current_users_sockets() {
        use std::os::unix::net::UnixListener;

        let dir = std::env::temp_dir().join(format!("ytm-discord-owner-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let regular = dir.join("discord-ipc-0");
        std::fs::write(&regular, b"not a socket").unwrap();
        let link = dir.join("discord-ipc-1");
        std::os::unix::fs::symlink(&regular, &link).unwrap();
        let socket = dir.join("discord-ipc-2");
        let listener = UnixListener::bind(&socket).unwrap();

        assert!(IpcStream::open(&regular).is_err());
        assert!(IpcStream::open(&link).is_err());
        let meta = std::fs::symlink_metadata(&socket).unwrap();
        let uid = current_uid().unwrap();
        assert!(is_trusted_ipc_socket(&meta, uid));
        assert!(!is_trusted_ipc_socket(&meta, uid.wrapping_add(1)));
        assert!(IpcStream::open_candidates(std::slice::from_ref(&regular)).is_err());
        assert!(IpcStream::open_candidates(&[regular, link, socket]).is_ok());

        drop(listener);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
