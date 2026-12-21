//! Sign-in through Google's own pages, in a Chromium window that ytm owns.
//!
//! ytm starts a Chromium-family browser with a private profile and the DevTools protocol on a
//! local port, polls the profile's cookies until YouTube's login cookie appears, then closes the
//! window. It does not use the automation mode that Google refuses sign-in from.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::{Value, json};
use tungstenite::{Message, WebSocket, stream::MaybeTlsStream};

use super::cookies::{Cookie, LOGIN_COOKIE, is_youtube};
use crate::{Error, Result};

/// The URL YouTube Music's own "Sign in" button opens.
const SIGN_IN_URL: &str = "https://accounts.google.com/ServiceLogin?ltmpl=music&service=youtube&passive=true\
    &continue=https%3A%2F%2Fwww.youtube.com%2Fsignin%3Faction_handle_signin%3Dtrue%26next%3Dhttps%253A%252F%252Fmusic.youtube.com%252F";

const BROWSERS: &[&str] =
    &["chromium", "google-chrome-stable", "google-chrome", "brave", "brave-browser", "microsoft-edge-stable"];

const GIVE_UP_AFTER: Duration = Duration::from_secs(15 * 60);
const POLL_EVERY: Duration = Duration::from_millis(500);
const DEVTOOLS_TIMEOUT: Duration = Duration::from_secs(20);

type Socket = WebSocket<MaybeTlsStream<std::net::TcpStream>>;

/// Opens the sign-in window and blocks until the user has signed in, then returns the YouTube
/// cookies. Closing the window cancels.
pub(super) fn sign_in(profile: &Path) -> Result<Vec<Cookie>> {
    let (mut window, mut devtools) =
        Window::open(profile, SIGN_IN_URL, &["--window-size=500,720", "--class=ytm-sign-in"])?;
    let deadline = Instant::now() + GIVE_UP_AFTER;
    loop {
        if Instant::now() > deadline {
            return Err(Error::SignIn("timed out".into()));
        }
        if window.closed() {
            return Err(Error::SignIn("the window was closed before you signed in".into()));
        }
        let cookies = youtube_cookies(&mut devtools)?;
        if cookies.iter().any(|c| c.name == LOGIN_COOKIE) {
            window.close(&mut devtools);
            return Ok(cookies);
        }
        std::thread::sleep(POLL_EVERY);
    }
}

/// A browser process that is killed if ytm lets go of it before it exits.
struct Window {
    child: Child,
}

impl Window {
    fn open(profile: &Path, url: &str, extra_args: &[&str]) -> Result<(Self, Socket)> {
        let browser = find_browser().ok_or_else(|| {
            Error::SignIn(format!("needs a Chromium-based browser; none of {} is installed", BROWSERS.join(", ")))
        })?;
        std::fs::create_dir_all(profile)?;
        let port_file = profile.join("DevToolsActivePort");
        std::fs::remove_file(&port_file).ok();

        let child = Command::new(browser)
            .arg(format!("--user-data-dir={}", profile.display()))
            .args(["--remote-debugging-port=0", "--no-first-run", "--no-default-browser-check"])
            .args(extra_args)
            .arg(format!("--app={url}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        let mut window = Self { child };
        let url = window.wait_for(|| read_devtools_url(&port_file), DEVTOOLS_TIMEOUT)?;
        let (socket, _) = tungstenite::connect(url)?;
        Ok((window, socket))
    }

    fn closed(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// Closing through DevTools lets Chromium write its profile out, so Google remembers the
    /// account for the next sign-in.
    fn close(&mut self, devtools: &mut Socket) {
        call(devtools, "Browser.close", json!({})).ok();
        let deadline = Instant::now() + Duration::from_secs(5);
        while !self.closed() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Polls `ready` until it returns a value, the window exits or `limit` passes.
    fn wait_for<T>(&mut self, mut ready: impl FnMut() -> Option<T>, limit: Duration) -> Result<T> {
        let deadline = Instant::now() + limit;
        loop {
            if let Some(value) = ready() {
                return Ok(value);
            }
            if self.closed() {
                return Err(Error::SignIn("the window closed".into()));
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

fn find_browser() -> Option<PathBuf> {
    let paths = std::env::var_os("PATH")?;
    BROWSERS.iter().find_map(|name| std::env::split_paths(&paths).map(|dir| dir.join(name)).find(|path| path.is_file()))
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

    /// Needs Chromium and the network: `cargo test -p ytm-core -- --ignored`.
    #[test]
    #[ignore = "starts a browser and uses the network"]
    fn reads_youtube_cookies_and_closes_the_browser() {
        let profile = std::env::temp_dir().join(format!("ytm-sign-in-test-{}", std::process::id()));
        let (mut window, mut devtools) =
            Window::open(&profile, "https://music.youtube.com/", &["--headless=new"]).unwrap();
        let cookies = window
            .wait_for(|| youtube_cookies(&mut devtools).ok().filter(|c| !c.is_empty()), DEVTOOLS_TIMEOUT)
            .unwrap();
        assert!(!cookies.iter().any(|c| c.name == LOGIN_COOKIE), "a new profile is signed out");
        assert!(to_netscape(&cookies).lines().count() > 1);
        window.close(&mut devtools);
        assert!(window.closed());
        std::fs::remove_dir_all(profile).ok();
    }
}
