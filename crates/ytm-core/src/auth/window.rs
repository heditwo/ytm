//! Sign-in in a Chromium window ytm owns. An open DevTools port sets `navigator.webdriver`,
//! which Google blocks, so the window runs plain; ytm watches History (Linux) or the title
//! (Windows), closes it to flush cookies, then reads cookies headless through DevTools.

use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

use super::browser;
use super::cookies::{Cookie, LOGIN_COOKIE, is_youtube};
use crate::{Error, Result, process};

/// YouTube Music's sign-in URL.
const SIGN_IN_URL: &str = "https://accounts.google.com/ServiceLogin?ltmpl=music&service=youtube&passive=true\
    &continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26next%3Dhttps%253A%252F%252Fmusic.youtube.com%252F";
const SIGNED_IN_URL: &str = "https://music.youtube.com/%";

const GIVE_UP_AFTER: Duration = Duration::from_secs(15 * 60);
/// Chromium commits History about every 10 s, so faster polling gains nothing.
const POLL_EVERY: Duration = Duration::from_secs(1);
const DEVTOOLS_TIMEOUT: Duration = Duration::from_secs(20);
const DEVTOOLS_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DEVTOOLS_IO_TIMEOUT: Duration = Duration::from_secs(10);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);
const PROCESS_TIMEOUT: Duration = Duration::from_secs(10);
/// Keeps the sign-in profile from running background apps, sync or Startup Boost.
const COMMON_FLAGS: &[&str] = &[
    "--no-first-run",
    "--no-default-browser-check",
    "--disable-background-mode",
    "--disable-sync",
    "--disable-background-networking",
    "--disable-features=msEdgeStartupBoost,msEdgeBackgroundRestartManager",
];
/// Chromium counts time in microseconds from 1601-01-01.
const UNIX_EPOCH_IN_CHROMIUM_SECONDS: u64 = 11_644_473_600;

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

/// Opens the sign-in window and returns the YouTube cookies once signed in.
pub(super) fn sign_in(profile: &Path) -> Result<Vec<Cookie>> {
    let result = sign_in_with_window(profile);
    let cleanup = remove_profile(profile);
    match result {
        Ok(cookies) => {
            cleanup?;
            Ok(cookies)
        }
        Err(err) => {
            let _ = cleanup;
            Err(err)
        }
    }
}

fn sign_in_with_window(profile: &Path) -> Result<Vec<Cookie>> {
    let opened = SystemTime::now();
    // --class names the window for Linux window managers.
    let mut window =
        Window::launch(profile, &["--window-size=500,720", "--class=ytm-sign-in", &format!("--app={SIGN_IN_URL}")])?;
    wait_for_youtube_music(&mut window, profile, opened)?;
    let cookies = read_cookies(profile)?;
    if cookies.iter().any(|c| c.name == LOGIN_COOKIE) {
        Ok(cookies)
    } else {
        Err(Error::SignIn("window closed before finishing".into()))
    }
}

/// Waits for music.youtube.com to load, then closes the window.
fn wait_for_youtube_music(window: &mut Window, profile: &Path, since: SystemTime) -> Result<()> {
    let deadline = Instant::now() + GIVE_UP_AFTER;
    loop {
        if window.closed() {
            return Ok(());
        }
        if window.shows_youtube_music() || visited_since(profile, SIGNED_IN_URL, since) {
            window.close();
            return Ok(());
        }
        if Instant::now() > deadline {
            window.close();
            return Err(Error::SignIn("timed out".into()));
        }
        std::thread::sleep(POLL_EVERY);
    }
}

/// History visit matching `pattern` (SQL LIKE) since `since`; read errors count as no.
fn visited_since(profile: &Path, pattern: &str, since: SystemTime) -> bool {
    let history = profile.join("Default").join("History");
    let Ok(db) = Connection::open_with_flags(
        format!("file:{}?immutable=1", history.display()),
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    ) else {
        return false;
    };
    let since = since.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() + UNIX_EPOCH_IN_CHROMIUM_SECONDS;
    db.query_row(
        "SELECT 1 FROM visits v JOIN urls u ON u.id = v.url WHERE u.url LIKE ?1 AND v.visit_time > ?2 LIMIT 1",
        rusqlite::params![pattern, (since * 1_000_000) as i64],
        |_| Ok(()),
    )
    .is_ok()
}

/// Reads YouTube cookies through headless DevTools, then removes the sign-in profile.
fn read_cookies(profile: &Path) -> Result<Vec<Cookie>> {
    let mut browser = Window::launch(profile, &["--headless=new", "--remote-debugging-port=0", "about:blank"])?;
    let mut devtools = browser.devtools(profile)?;
    let cookies = youtube_cookies(&mut devtools);
    call(&mut devtools, "Browser.close", json!({})).ok();
    drop(devtools);
    browser.terminate();
    drop(browser);
    let cookies = cookies?;
    remove_profile(profile)?;
    Ok(cookies)
}

/// Browser process and its profile; all processes for the profile die on drop.
struct Window {
    child: Child,
    profile: PathBuf,
    terminated: bool,
}

impl Window {
    fn launch(profile: &Path, args: &[&str]) -> Result<Self> {
        kill_profile_processes(profile);
        let browser = browser::find()
            .ok_or_else(|| Error::SignIn(format!("needs a Chromium-based browser such as {}", browser::KNOWN)))?;
        crate::paths::ensure_private_dir(profile)?;
        std::fs::remove_file(profile.join("DevToolsActivePort")).ok();
        let mut command = Command::new(&browser);
        // Edge can relaunch itself, so keep the original child to monitor.
        #[cfg(windows)]
        if browser.file_name().is_some_and(|name| name.eq_ignore_ascii_case("msedge.exe")) {
            command.arg("--edge-skip-compat-layer-relaunch");
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let child = command
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(COMMON_FLAGS)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self { child, profile: profile.to_path_buf(), terminated: false })
    }

    fn devtools(&mut self, profile: &Path) -> Result<Socket> {
        let port_file = profile.join("DevToolsActivePort");
        let (addr, url) = self.wait_for(|| read_devtools_url(&port_file), DEVTOOLS_TIMEOUT)?;
        let stream = TcpStream::connect_timeout(&addr, DEVTOOLS_CONNECT_TIMEOUT)?;
        stream.set_nodelay(true)?;
        stream.set_read_timeout(Some(DEVTOOLS_IO_TIMEOUT))?;
        stream.set_write_timeout(Some(DEVTOOLS_IO_TIMEOUT))?;
        let (socket, _) = tungstenite::client(url, MaybeTlsStream::Plain(stream)).map_err(|err| match err {
            tungstenite::HandshakeError::Failure(err) => Error::from(err),
            tungstenite::HandshakeError::Interrupted(_) => Error::SignIn("DevTools handshake interrupted".into()),
        })?;
        Ok(socket)
    }

    fn shows_youtube_music(&self) -> bool {
        super::window_title::shows_youtube_music(self.child.id())
    }

    fn closed(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// Requests a clean quit so cookies and History flush; kills if it hangs.
    fn close(&mut self) {
        let pid = self.child.id().to_string();
        #[cfg(windows)]
        let asked = {
            let mut command = process::helper("taskkill");
            command.args(["/PID", &pid]);
            process::output_with_timeout(&mut command, CLOSE_TIMEOUT)
        };
        #[cfg(not(windows))]
        let asked = {
            let mut command = process::helper("kill");
            command.args(["-TERM", &pid]);
            process::output_with_timeout(&mut command, CLOSE_TIMEOUT)
        };
        if asked.is_err() {
            self.child.kill().ok();
        }
        self.wait_exit();
        if !self.closed() {
            self.child.kill().ok();
            self.wait_exit();
        }
        self.terminate();
    }

    /// Kills the whole browser tree for this profile and waits for every process to exit.
    fn terminate(&mut self) {
        if self.terminated {
            return;
        }
        if !self.closed() {
            kill_process(self.child.id());
            self.child.kill().ok();
        }
        kill_profile_processes(&self.profile);
        self.wait_exit();
        self.child.wait().ok();
        self.terminated = true;
    }

    fn wait_exit(&mut self) {
        let deadline = Instant::now() + CLOSE_TIMEOUT;
        while !self.closed() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn wait_for<T>(&mut self, mut ready: impl FnMut() -> Option<T>, limit: Duration) -> Result<T> {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(value) = ready() {
                return Ok(value);
            }
            if self.closed() {
                return Err(Error::SignIn("the browser closed".into()));
            }
            if Instant::now() > deadline {
                return Err(Error::SignIn("the browser did not respond".into()));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        self.terminate();
    }
}

/// Deletes the sign-in profile after its cookies are copied; retries Windows file locks.
fn remove_profile(profile: &Path) -> Result<()> {
    const ATTEMPTS: u32 = 20;
    let mut last_error = None;
    for attempt in 0..ATTEMPTS {
        match std::fs::remove_dir_all(profile) {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(err) => last_error = Some(err),
        }
        if attempt + 1 < ATTEMPTS {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    match last_error {
        Some(err) => Err(err.into()),
        None => Ok(()),
    }
}

fn kill_profile_processes(profile: &Path) {
    let deadline = Instant::now() + PROCESS_TIMEOUT;
    loop {
        let pids = profile_processes(profile);
        if pids.is_empty() {
            return;
        }
        for pid in &pids {
            kill_process(*pid);
        }
        if Instant::now() >= deadline {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(windows)]
fn profile_processes(profile: &Path) -> Vec<u32> {
    let path = profile.display().to_string().replace('\u{27}', "''");
    let script = format!(
        "Get-CimInstance Win32_Process -Filter \"Name='msedge.exe' OR Name='chrome.exe' OR Name='brave.exe' OR Name='vivaldi.exe' OR Name='chromium.exe'\" | Where-Object {{ $_.CommandLine -and $_.CommandLine.IndexOf('{path}', [System.StringComparison]::OrdinalIgnoreCase) -ge 0 }} | ForEach-Object {{ $_.ProcessId }}"
    );
    let mut command = process::helper("powershell");
    command.args(["-NoProfile", "-NonInteractive", "-Command", &script]);
    let Ok(output) = process::output_with_timeout(&mut command, PROCESS_TIMEOUT) else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout).lines().filter_map(|line| line.trim().parse().ok()).collect()
}

#[cfg(windows)]
fn kill_process(pid: u32) {
    let pid = pid.to_string();
    let mut command = process::helper("taskkill");
    command.args(["/PID", &pid, "/T", "/F"]);
    let _ = process::output_with_timeout(&mut command, PROCESS_TIMEOUT);
}

#[cfg(target_os = "linux")]
fn profile_processes(profile: &Path) -> Vec<u32> {
    use std::collections::{BTreeSet, HashMap};

    let needle = format!("--user-data-dir={}", profile.display());
    let needle = needle.as_bytes();
    let self_pid = std::process::id();
    let mut roots = Vec::new();
    let mut parents = HashMap::new();
    let Ok(entries) = std::fs::read_dir("/proc") else {
        return roots;
    };
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let dir = entry.path();
        if let Ok(stat) = std::fs::read_to_string(dir.join("stat"))
            && let Some((ppid, _)) = proc_parent_and_group(&stat)
        {
            parents.insert(pid, ppid);
        }
        if let Ok(cmdline) = std::fs::read(dir.join("cmdline"))
            && cmdline.split(|byte| *byte == 0).any(|arg| arg == needle)
        {
            roots.push(pid);
        }
    }
    if roots.is_empty() {
        return roots;
    }
    let mut tree: BTreeSet<u32> = roots.iter().copied().collect();
    loop {
        let mut added = false;
        for (&pid, &ppid) in &parents {
            if tree.contains(&ppid) && tree.insert(pid) {
                added = true;
            }
        }
        if !added {
            break;
        }
    }
    tree.into_iter().filter(|pid| *pid != self_pid).collect()
}

#[cfg(target_os = "linux")]
fn proc_parent_and_group(stat: &str) -> Option<(u32, u32)> {
    let after_comm = stat.rsplit_once(')')?.1;
    let mut fields = after_comm.split_whitespace();
    fields.next()?;
    let ppid = fields.next()?.parse().ok()?;
    let pgrp = fields.next()?.parse().ok()?;
    Some((ppid, pgrp))
}

#[cfg(target_os = "linux")]
fn kill_process(pid: u32) {
    let self_group = std::fs::read_to_string("/proc/self/stat")
        .ok()
        .and_then(|stat| proc_parent_and_group(&stat))
        .map(|(_, group)| group);
    let group = std::fs::read_to_string(format!("/proc/{pid}/stat"))
        .ok()
        .and_then(|stat| proc_parent_and_group(&stat))
        .map(|(_, group)| group);
    let mut command = process::helper("kill");
    if let Some(group) = group
        && Some(group) != self_group
        && group > 1
    {
        command.args(["-KILL", &format!("-{group}")]);
    } else {
        command.args(["-KILL", &pid.to_string()]);
    }
    let _ = process::output_with_timeout(&mut command, PROCESS_TIMEOUT);
}

#[cfg(not(any(windows, target_os = "linux")))]
fn profile_processes(_: &Path) -> Vec<u32> {
    Vec::new()
}

#[cfg(not(any(windows, target_os = "linux")))]
fn kill_process(_: u32) {}

/// Chromium writes its DevTools port and browser target path here.
fn read_devtools_url(file: &Path) -> Option<(SocketAddr, String)> {
    let contents = std::fs::read_to_string(file).ok()?;
    let mut lines = contents.lines();
    let port: u16 = lines.next()?.trim().parse().ok()?;
    let path = lines.next()?.trim();
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    Some((addr, format!("ws://127.0.0.1:{port}{path}")))
}

fn call(devtools: &mut Socket, method: &str, params: Value) -> Result<Value> {
    const ID: u64 = 1;
    let deadline = Instant::now() + DEVTOOLS_TIMEOUT;
    devtools.send(Message::text(json!({ "id": ID, "method": method, "params": params }).to_string()))?;
    loop {
        if Instant::now() >= deadline {
            return Err(Error::SignIn(format!("DevTools {method} timed out")));
        }
        let Message::Text(text) = devtools.read()? else { continue };
        let mut reply: Value = serde_json::from_str(text.as_str())?;
        if reply["id"] != ID {
            continue;
        }
        if let Some(err) = reply.get("error") {
            return Err(Error::SignIn(format!("DevTools {method} failed: {err}")));
        }
        return Ok(reply["result"].take());
    }
}

fn youtube_cookies(devtools: &mut Socket) -> Result<Vec<Cookie>> {
    let result = call(devtools, "Storage.getCookies", json!({}))?;
    Ok(result["cookies"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some(Cookie {
                domain: c["domain"].as_str()?.to_owned(),
                path: c["path"].as_str().unwrap_or("/").to_owned(),
                secure: c["secure"].as_bool().unwrap_or(false),
                expires: c["expires"].as_f64().map_or(0, |e| e.max(0.0) as i64),
                name: c["name"].as_str()?.to_owned(),
                value: c["value"].as_str()?.to_owned(),
            })
        })
        .filter(|c| is_youtube(&c.domain))
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::cookies::to_netscape;

    #[test]
    fn browser_flags_disable_background_mode_and_startup_boost() {
        for flag in [
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-background-mode",
            "--disable-sync",
            "--disable-background-networking",
        ] {
            assert!(COMMON_FLAGS.contains(&flag), "missing {flag}");
        }
        assert!(
            COMMON_FLAGS
                .iter()
                .any(|flag| flag.starts_with("--disable-features=") && flag.contains("msEdgeStartupBoost")),
            "Startup Boost is disabled"
        );
        assert!(
            !COMMON_FLAGS.iter().any(|flag| flag.contains("--no-startup-window")),
            "--no-startup-window starts a hidden background browser"
        );
    }

    #[test]
    fn removing_the_sign_in_profile_deletes_it_and_accepts_a_missing_profile() {
        let profile = std::env::temp_dir().join(format!("ytm-window-profile-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&profile);
        std::fs::create_dir_all(profile.join("Default")).unwrap();
        std::fs::write(profile.join("Default/Cookies"), "cookies").unwrap();
        remove_profile(&profile).unwrap();
        assert!(!profile.exists(), "profile directory removed");
        remove_profile(&profile).unwrap();
    }

    /// End-to-end sign-in flow; needs Chromium and network.
    #[test]
    #[ignore = "starts a browser and uses the network"]
    fn sees_the_visit_closes_the_browser_and_reads_its_cookies() {
        let profile = std::env::temp_dir().join(format!("ytm-sign-in-test-{}", std::process::id()));
        let opened = SystemTime::now();
        let mut window = Window::launch(&profile, &["--headless=new", "https://music.youtube.com/"]).unwrap();
        window
            .wait_for(|| visited_since(&profile, SIGNED_IN_URL, opened).then_some(()), Duration::from_secs(60))
            .unwrap();
        window.close();
        assert!(window.closed(), "closed on request");
        assert!(profile_processes(&profile).is_empty(), "close leaves no browser process for the profile");
        assert!(
            !visited_since(&profile, SIGNED_IN_URL, SystemTime::now()),
            "only visits after the window opened count"
        );

        let cookies = read_cookies(&profile).unwrap();
        assert!(profile_processes(&profile).is_empty(), "cookie read leaves no browser process for the profile");
        assert!(!profile.exists(), "sign-in profile removed after reading cookies");
        assert!(!cookies.is_empty(), "YouTube set cookies");
        assert!(!cookies.iter().any(|c| c.name == LOGIN_COOKIE), "a new profile is signed out");
        assert!(to_netscape(&cookies).lines().count() > 1);
    }
    #[cfg(windows)]
    fn edge_processes(profile: &Path) -> Vec<(u32, String)> {
        let path = profile.display().to_string().replace('\'', "''");
        let script = format!(
            "Get-CimInstance Win32_Process -Filter \"Name='msedge.exe'\" | Where-Object {{ $_.CommandLine -like '*{path}*' }} | ForEach-Object {{ \"{{0}}`t{{1}}\" -f $_.ProcessId, $_.CommandLine }}"
        );
        let Ok(output) =
            process::helper("powershell").args(["-NoProfile", "-NonInteractive", "-Command", &script]).output()
        else {
            return Vec::new();
        };
        String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| {
                let (pid, command) = line.split_once('\t')?;
                Some((pid.trim().parse().ok()?, command.to_owned()))
            })
            .collect()
    }

    #[cfg(windows)]
    struct EdgeCleanup(std::path::PathBuf);

    #[cfg(windows)]
    impl Drop for EdgeCleanup {
        fn drop(&mut self) {
            kill_profile_processes(&self.0);
            remove_profile(&self.0).ok();
        }
    }

    /// Edge sign-in diagnostics; run with `--ignored --nocapture edge_window`.
    #[cfg(windows)]
    #[test]
    #[ignore = "starts Edge on a Windows desktop"]
    #[allow(clippy::print_stdout)]
    fn edge_window_reaches_youtube_music_and_closes() {
        let profile = std::env::temp_dir().join(format!("ytm-edge-window-test-{}", std::process::id()));
        let cleanup = EdgeCleanup(profile.clone());
        let started = Instant::now();
        let compat = std::env::var("__COMPAT_LAYER").unwrap_or_else(|_| "(unset)".into());
        println!("[{:7.3}s] profile={} __COMPAT_LAYER={compat} msedge={:?}", 0.0, profile.display(), browser::find());
        let mut window = Window::launch(&profile, &["--app=https://music.youtube.com/"]).unwrap();
        let pid = window.child.id();
        println!("[{:7.3}s] launched original msedge child pid={pid}", started.elapsed().as_secs_f64());

        let mut title_seen = false;
        let mut child_command_reported = false;
        let mut relaunch_reported = false;
        let mut relaunch_at: Option<Instant> = None;
        while started.elapsed() < Duration::from_secs(60) {
            let status = window.child.try_wait().unwrap();
            let alive = status.is_none();
            let title = super::super::window_title::shows_youtube_music(pid);
            let processes = edge_processes(&profile);
            let others: Vec<u32> = processes
                .iter()
                .filter(|(other, command)| *other != pid && !command.contains("--type="))
                .map(|(other, _)| *other)
                .collect();
            let pids: Vec<u32> = processes.iter().map(|(other, _)| *other).collect();
            title_seen |= title;
            println!(
                "[{:7.3}s] child_alive={alive} exit={:?} title={title} other_browser_pids={others:?} profile_edge_pids={pids:?}",
                started.elapsed().as_secs_f64(),
                status.as_ref().map(|status| status.to_string()),
            );
            if !child_command_reported && let Some((_, command)) = processes.iter().find(|(other, _)| *other == pid) {
                child_command_reported = true;
                println!(
                    "[{:7.3}s] child command={}",
                    started.elapsed().as_secs_f64(),
                    command.chars().take(600).collect::<String>(),
                );
            }
            if !relaunch_reported
                && let Some((other, command)) =
                    processes.iter().find(|(other, command)| *other != pid && !command.contains("--type="))
            {
                relaunch_reported = true;
                println!(
                    "[{:7.3}s] other browser process pid={other} command={}",
                    started.elapsed().as_secs_f64(),
                    command.chars().take(300).collect::<String>(),
                );
            }
            if title_seen {
                break;
            }
            if !alive && !others.is_empty() {
                let at = *relaunch_at.get_or_insert_with(Instant::now);
                if at.elapsed() >= Duration::from_secs(1) {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }

        window.close();
        let closed = window.closed();
        println!("[{:7.3}s] after close: closed={closed} title_seen={title_seen}", started.elapsed().as_secs_f64());
        for (pid, command) in edge_processes(&profile) {
            println!(
                "[{:7.3}s] after close process pid={pid} command={}",
                started.elapsed().as_secs_f64(),
                command.chars().take(300).collect::<String>(),
            );
        }
        let cookies = read_cookies(&profile);
        let read_done = Instant::now();
        println!("[{:7.3}s] read_cookies done", started.elapsed().as_secs_f64());
        match &cookies {
            Ok(cookies) => println!(
                "[{:7.3}s] read_cookies -> {} cookies: {:?}",
                started.elapsed().as_secs_f64(),
                cookies.len(),
                cookies.iter().map(|cookie| cookie.name.as_str()).collect::<Vec<_>>(),
            ),
            Err(err) => println!("[{:7.3}s] read_cookies -> ERROR: {err}", started.elapsed().as_secs_f64()),
        }
        let mut lingering = Vec::new();
        for wait in [1u64, 10, 60] {
            let deadline = read_done + Duration::from_secs(wait);
            while Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(100));
            }
            let processes = edge_processes(&profile);
            println!(
                "[{:7.3}s] after read_cookies +{wait}s: {} profile process(es)",
                started.elapsed().as_secs_f64(),
                processes.len(),
            );
            for (pid, command) in &processes {
                println!(
                    "[{:7.3}s]   pid={pid} command={}",
                    started.elapsed().as_secs_f64(),
                    command.chars().take(300).collect::<String>(),
                );
            }
            if !processes.is_empty() {
                lingering.push((wait, processes));
            }
        }
        assert!(closed, "window.close() ends the original msedge child");
        assert!(title_seen, "window_title::shows_youtube_music({pid}) sees the YouTube Music window");
        assert!(lingering.is_empty(), "Edge processes keep the profile alive: {lingering:?}");
        assert!(!profile.exists(), "sign-in profile removed after reading cookies");
        let cookies = cookies.expect("headless browser reads cookies");
        assert!(!cookies.is_empty(), "YouTube set cookies");
        assert!(!cookies.iter().any(|cookie| cookie.name == LOGIN_COOKIE), "a new profile is signed out");
        println!("[{:7.3}s] PASS", started.elapsed().as_secs_f64());
        drop(cleanup);
    }
}
