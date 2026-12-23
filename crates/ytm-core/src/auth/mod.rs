//! Sign-in through a real browser: Google blocks embedded web views and third-party OAuth.
//! Sessions are stored owner-only in rustypipe's cache (API calls) and cookies.txt (yt-dlp).
//! A cookies.txt file is the fallback when no browser is available.

mod browser;
mod cookies;
mod window;
mod window_title;

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::cookie::CookieStore;
use reqwest::header::HeaderValue;
use rustypipe::client::{ClientType, RustyPipe};
use tokio::runtime::Handle;
use tokio::sync::Notify;
use url::Url;

use crate::Result;
use crate::paths::{self, Paths};

pub(crate) struct Auth {
    rt: Handle,
    rp: RustyPipe,
    paths: Paths,
    cookies: SessionCookies,
}

impl Auth {
    pub(crate) fn new(rt: Handle, rp: RustyPipe, paths: Paths, cookies: SessionCookies) -> Self {
        cookies.attach(&rp);
        Self { rt, rp, paths, cookies }
    }

    pub(crate) fn is_signed_in(&self) -> bool {
        self.rp.query().auth_enabled(ClientType::DesktopMusic)
    }

    pub(crate) fn sign_in_with_window(&self) -> Result<()> {
        let cookies = window::sign_in(&self.paths.sign_in_profile())?;
        self.store(&cookies::to_netscape(&cookies))
    }

    pub(crate) fn sign_in_with_cookies_txt(&self, cookies_txt: &str) -> Result<()> {
        self.store(cookies_txt)
    }

    /// Forgets the session and browser profile, so the next sign-in asks for an account.
    pub(crate) fn sign_out(&self) -> Result<()> {
        self.rt.block_on(self.rp.user_auth_remove_cookie()).ok();
        self.cookies.remove()?;
        paths::remove_if_exists(&self.paths.sign_in_profile())
    }

    /// rustypipe validates cookies against youtube.com before keeping them.
    fn store(&self, cookies_txt: &str) -> Result<()> {
        let youtube = cookies::youtube_only(cookies_txt);
        self.cookies.suspend();
        let result = (|| {
            self.rt.block_on(self.rp.user_auth_set_cookie_txt(&youtube))?;
            paths::restrict_to_owner(&self.paths.rustypipe_cache())?;
            self.cookies.replace(&youtube)
        })();
        self.cookies.resume();
        result
    }
}

/// Captures Set-Cookie updates from requests and keeps cookies.txt and rustypipe in step.
#[derive(Clone)]
pub(crate) struct SessionCookies {
    inner: Arc<SessionCookiesInner>,
}

struct SessionCookiesInner {
    cookies_txt: PathBuf,
    rustypipe_cache: PathBuf,
    file: Mutex<()>,
    rp: Mutex<Option<RustyPipe>>,
    last_synced: Mutex<Option<String>>,
    dirty: AtomicBool,
    notify: Notify,
    suspended: AtomicUsize,
}

impl SessionCookies {
    pub(crate) fn new(rt: Handle, paths: &Paths) -> Self {
        Self::with_paths(rt, paths.cookies_txt(), paths.rustypipe_cache())
    }

    fn with_paths(rt: Handle, cookies_txt: PathBuf, rustypipe_cache: PathBuf) -> Self {
        let last_synced =
            fs::read_to_string(&cookies_txt).ok().map(|text| cookies::request_cookie(&cookies::parse_netscape(&text)));
        let inner = Arc::new(SessionCookiesInner {
            cookies_txt,
            rustypipe_cache,
            file: Mutex::new(()),
            rp: Mutex::new(None),
            last_synced: Mutex::new(last_synced),
            dirty: AtomicBool::new(false),
            notify: Notify::new(),
            suspended: AtomicUsize::new(0),
        });
        let task = Arc::clone(&inner);
        rt.spawn(async move { sync_cookies(task).await });
        Self { inner }
    }

    fn attach(&self, rp: &RustyPipe) {
        *self.inner.rp.lock().unwrap() = Some(rp.clone());
    }

    fn suspend(&self) {
        self.inner.suspended.fetch_add(1, Ordering::SeqCst);
    }

    fn resume(&self) {
        self.inner.suspended.fetch_sub(1, Ordering::SeqCst);
    }

    fn replace(&self, cookies_txt: &str) -> Result<()> {
        let _guard = self.inner.file.lock().unwrap();
        paths::write_private(&self.inner.cookies_txt, cookies_txt)?;
        let header = cookies::request_cookie(&cookies::parse_netscape(cookies_txt));
        *self.inner.last_synced.lock().unwrap() = Some(header);
        self.inner.dirty.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn remove(&self) -> Result<()> {
        let _guard = self.inner.file.lock().unwrap();
        paths::remove_if_exists(&self.inner.cookies_txt)?;
        *self.inner.last_synced.lock().unwrap() = None;
        self.inner.dirty.store(false, Ordering::SeqCst);
        Ok(())
    }
}

impl CookieStore for SessionCookies {
    fn set_cookies(&self, headers: &mut dyn Iterator<Item = &HeaderValue>, url: &Url) {
        if self.inner.suspended.load(Ordering::SeqCst) > 0 {
            return;
        }
        let Some(host) = url.host_str() else { return };
        if !cookies::is_youtube(host) {
            return;
        }
        let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        let _guard = self.inner.file.lock().unwrap();
        if !self.inner.cookies_txt.is_file() {
            return;
        }
        let Ok(text) = fs::read_to_string(&self.inner.cookies_txt) else { return };
        let mut jar = cookies::parse_netscape(&text);
        let old_header = cookies::request_cookie(&jar);
        let mut changed = Vec::new();
        for header in headers {
            let Ok(header) = header.to_str() else { continue };
            if let Some(name) = cookies::apply_set_cookie_header(&mut jar, header, url, now) {
                changed.push(name);
            }
        }
        if changed.is_empty() {
            return;
        }
        let new_text = cookies::to_netscape(&jar);
        if let Err(err) = paths::write_private(&self.inner.cookies_txt, &new_text) {
            eprintln!("ytm: save session cookies: {err}");
            return;
        }
        eprintln!("ytm: updated session cookies from response: {}", changed.join(", "));
        if cookies::request_cookie(&jar) != old_header {
            self.inner.dirty.store(true, Ordering::SeqCst);
            self.inner.notify.notify_one();
        }
    }

    fn cookies(&self, _url: &Url) -> Option<HeaderValue> {
        None
    }
}

async fn sync_cookies(inner: Arc<SessionCookiesInner>) {
    let mut sweep = tokio::time::interval(Duration::from_secs(30));
    sweep.tick().await;
    loop {
        tokio::select! {
            _ = inner.notify.notified() => {}
            _ = sweep.tick() => {
                let header = {
                    let _guard = inner.file.lock().unwrap();
                    fs::read_to_string(&inner.cookies_txt)
                        .ok()
                        .map(|text| cookies::request_cookie(&cookies::parse_netscape(&text)))
                };
                if let Some(header) = header
                    && !header.is_empty()
                    && inner.last_synced.lock().unwrap().as_deref() != Some(header.as_str())
                {
                    inner.dirty.store(true, Ordering::SeqCst);
                }
            }
        }
        let mut attempts = 0;
        while inner.dirty.swap(false, Ordering::SeqCst) && attempts < 3 {
            attempts += 1;
            let (text, header) = {
                let _guard = inner.file.lock().unwrap();
                let Ok(text) = fs::read_to_string(&inner.cookies_txt) else { break };
                let header = cookies::request_cookie(&cookies::parse_netscape(&text));
                (text, header)
            };
            if header.is_empty() {
                break;
            }
            if inner.last_synced.lock().unwrap().as_deref() == Some(header.as_str()) {
                continue;
            }
            let Some(rp) = inner.rp.lock().unwrap().clone() else {
                inner.dirty.store(true, Ordering::SeqCst);
                break;
            };
            inner.suspended.fetch_add(1, Ordering::SeqCst);
            let synced = rp.user_auth_set_cookie_txt(&text).await;
            inner.suspended.fetch_sub(1, Ordering::SeqCst);
            match synced {
                Ok(()) => {
                    if let Err(err) = paths::restrict_to_owner(&inner.rustypipe_cache) {
                        eprintln!("ytm: restrict rustypipe cache: {err}");
                    }
                    *inner.last_synced.lock().unwrap() = Some(header);
                    eprintln!("ytm: applied updated session cookies to the YouTube client");
                }
                Err(err) => {
                    eprintln!("ytm: apply updated session cookies: {err}");
                    *inner.last_synced.lock().unwrap() = Some(header);
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "uses the network and a copy of a signed-in cookies.txt from YTM_TEST_COOKIES"]
    fn persists_set_cookie_updates_from_a_live_youtube_page() {
        let source = std::env::var("YTM_TEST_COOKIES").expect("set YTM_TEST_COOKIES to a cookies.txt copy");
        let text = fs::read_to_string(source).unwrap();
        let mut jar = cookies::parse_netscape(&text);
        assert!(!jar.is_empty(), "test cookie copy must be signed in");
        let mut found = false;
        for cookie in &mut jar {
            if cookie.name == "SIDCC" {
                cookie.value = "stale".into();
                found = true;
            }
        }
        if !found {
            jar.push(cookies::Cookie {
                domain: ".youtube.com".into(),
                path: "/".into(),
                secure: true,
                expires: 0,
                name: "SIDCC".into(),
                value: "stale".into(),
            });
        }
        let dir = std::env::temp_dir().join(format!("ytm-cookie-live-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let cookie_path = dir.join("cookies.txt");
        paths::write_private(&cookie_path, &cookies::to_netscape(&jar)).unwrap();
        let before = cookies::request_cookie(&cookies::parse_netscape(&fs::read_to_string(&cookie_path).unwrap()));
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let session = SessionCookies::with_paths(runtime.handle().clone(), cookie_path.clone(), dir.join("cache.json"));
        runtime.block_on(async {
            let client = reqwest::Client::builder()
                .cookie_provider(Arc::new(session.clone()))
                .timeout(std::time::Duration::from_secs(20))
                .build()
                .unwrap();
            let response = client
                .get("https://music.youtube.com/")
                .header("User-Agent", "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0")
                .header("Cookie", before.clone())
                .send()
                .await
                .unwrap();
            assert!(response.status().is_success());
            response.text().await.unwrap();
        });
        let after_text = fs::read_to_string(&cookie_path).unwrap();
        let after = cookies::parse_netscape(&after_text);
        let sidcc = after.iter().find(|c| c.name == "SIDCC").map(|c| c.value.as_str());
        assert!(sidcc.is_some_and(|value| value != "stale"), "SIDCC should be updated from Set-Cookie");
        assert_ne!(cookies::request_cookie(&after), before);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&cookie_path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        fs::remove_dir_all(&dir).ok();
    }
}
