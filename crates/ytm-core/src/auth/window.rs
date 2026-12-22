//! Sign-in through Google's own pages, in a Chromium window that ytm owns.
//!
//! Google refuses sign-in from automated browsers, and Chromium reports itself as automated
//! (`navigator.webdriver`) whenever its DevTools port is open. So the sign-in window is a plain
//! browser with a private profile, and ytm watches it from outside:
//!
//! 1. The window opens Google's sign-in page, which continues to music.youtube.com.
//! 2. ytm watches for the window reaching music.youtube.com, then closes the browser cleanly so
//!    it writes its cookies to disk. On Linux it reads the visit from the profile's History
//!    database (URLs are stored in plain text). On Windows the browser locks that database, so
//!    ytm reads the window's title instead (see `window_title`).
//! 3. ytm starts the same profile headless with DevTools, where no Google page runs, and asks
//!    the browser for its YouTube cookies. The browser decrypts them itself, which also works
//!    where only the browser can (Chrome's app-bound encryption on Windows).

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};
use serde_json::{Value, json};
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

use super::browser;
use super::cookies::{Cookie, LOGIN_COOKIE, is_youtube};
use crate::{Error, Result, process};

/// The URL YouTube Music's own "Sign in" button opens.
const SIGN_IN_URL: &str = "https://accounts.google.com/ServiceLogin?ltmpl=music&service=youtube&passive=true\
    &continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26next%3Dhttps%253A%252F%252Fmusic.youtube.com%252F";
const SIGNED_IN_URL: &str = "https://music.youtube.com/%";

const GIVE_UP_AFTER: Duration = Duration::from_secs(15 * 60);
/// Chromium commits History about every 10 s, so faster polling gains nothing.
const POLL_EVERY: Duration = Duration::from_secs(1);
const DEVTOOLS_TIMEOUT: Duration = Duration::from_secs(20);
const CLOSE_TIMEOUT: Duration = Duration::from_secs(10);
/// Chromium counts time in microseconds from 1601-01-01.
const UNIX_EPOCH_IN_CHROMIUM_SECONDS: u64 = 11_644_473_600;

type Socket = WebSocket<MaybeTlsStream<std::net::TcpStream>>;

/// Opens the sign-in window and blocks until the user has signed in, then returns the YouTube
/// cookies.
pub(super) fn sign_in(profile: &Path) -> Result<Vec<Cookie>> {
    let opened = SystemTime::now();
    // --class names the window for Linux window managers; other platforms ignore it.
    let mut window =
        Window::launch(profile, &["--window-size=500,720", "--class=ytm-sign-in", &format!("--app={SIGN_IN_URL}")])?;
    wait_for_youtube_music(&mut window, profile, opened)?;
    let cookies = read_cookies(profile)?;
    if cookies.iter().any(|c| c.name == LOGIN_COOKIE) {
        Ok(cookies)
    } else {
        Err(Error::SignIn("the window closed before you signed in".into()))
    }
}

/// Returns once the window reached music.youtube.com (and is closed) or the user closed it.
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

/// Whether the profile's History has a visit to a URL matching `pattern` (SQL `LIKE`) since
/// `since`. Any read problem, such as a locked or half-written file, counts as no.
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

/// Starts the profile headless with DevTools and asks the browser for its YouTube cookies.
fn read_cookies(profile: &Path) -> Result<Vec<Cookie>> {
    let mut browser = Window::launch(profile, &["--headless=new", "--remote-debugging-port=0", "about:blank"])?;
    let mut devtools = browser.devtools(profile)?;
    let cookies = youtube_cookies(&mut devtools);
    call(&mut devtools, "Browser.close", json!({})).ok();
    browser.wait_exit();
    cookies
}

/// A browser process that is killed if ytm lets go of it before it exits.
struct Window {
    child: Child,
}

impl Window {
    fn launch(profile: &Path, args: &[&str]) -> Result<Self> {
        let browser = browser::find()
            .ok_or_else(|| Error::SignIn(format!("needs a Chromium-based browser such as {}", browser::KNOWN)))?;
        std::fs::create_dir_all(profile)?;
        std::fs::remove_file(profile.join("DevToolsActivePort")).ok();
        let mut command = Command::new(&browser);
        // Edge can relaunch itself and exit the process we monitor. Keep the
        // original child for both the sign-in window and the headless step.
        #[cfg(windows)]
        if browser.file_name().is_some_and(|name| name.eq_ignore_ascii_case("msedge.exe")) {
            command.arg("--edge-skip-compat-layer-relaunch");
        }
        let child = command
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(["--no-first-run", "--no-default-browser-check"])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self { child })
    }

    /// Connects to a browser started with `--remote-debugging-port=0`.
    fn devtools(&mut self, profile: &Path) -> Result<Socket> {
        let port_file = profile.join("DevToolsActivePort");
        let url = self.wait_for(|| read_devtools_url(&port_file), DEVTOOLS_TIMEOUT)?;
        let (socket, _) = tungstenite::connect(url)?;
        Ok(socket)
    }

    fn shows_youtube_music(&self) -> bool {
        super::window_title::shows_youtube_music(self.child.id())
    }

    fn closed(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// Asks the browser to quit the way a user would, so it writes cookies and History to disk
    /// and Google remembers the account for the next sign-in. Kills it if it does not quit.
    fn close(&mut self) {
        let pid = self.child.id().to_string();
        #[cfg(windows)]
        let asked = process::helper("taskkill").args(["/PID", &pid]).status();
        #[cfg(not(windows))]
        let asked = process::helper("kill").args(["-TERM", &pid]).status();
        if asked.is_err() {
            self.child.kill().ok();
        }
        self.wait_exit();
    }

    fn wait_exit(&mut self) {
        let deadline = Instant::now() + CLOSE_TIMEOUT;
        while !self.closed() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Polls `ready` until it returns a value, the browser exits or `limit` passes.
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
        if !self.closed() {
            self.child.kill().ok();
        }
        self.child.wait().ok();
    }
}

/// Once DevTools listens, Chromium writes its port and browser target path to this file.
fn read_devtools_url(file: &Path) -> Option<String> {
    let contents = std::fs::read_to_string(file).ok()?;
    let mut lines = contents.lines();
    let port: u16 = lines.next()?.trim().parse().ok()?;
    let path = lines.next()?.trim();
    Some(format!("ws://127.0.0.1:{port}{path}"))
}

fn call(devtools: &mut Socket, method: &str, params: Value) -> Result<Value> {
    const ID: u64 = 1;
    devtools.send(Message::text(json!({ "id": ID, "method": method, "params": params }).to_string()))?;
    loop {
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

    /// The whole flow without Google: a browser with no DevTools visits music.youtube.com, ytm
    /// sees the visit in History, closes the browser, and reads the cookies headless. Needs
    /// Chromium and the network: `cargo test -p ytm-core -- --ignored`.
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
        assert!(
            !visited_since(&profile, SIGNED_IN_URL, SystemTime::now()),
            "only visits after the window opened count"
        );

        let cookies = read_cookies(&profile).unwrap();
        assert!(!cookies.is_empty(), "YouTube set cookies");
        assert!(!cookies.iter().any(|c| c.name == LOGIN_COOKIE), "a new profile is signed out");
        assert!(to_netscape(&cookies).lines().count() > 1);
        std::fs::remove_dir_all(profile).ok();
    }
}
