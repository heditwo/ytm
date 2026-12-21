//! Signing in to YouTube Music.
//!
//! YouTube Music has no public API and no OAuth that third-party clients can still use: Google
//! turned off the TV device-code flow for them and blocks sign-in inside embedded web views. So,
//! like other desktop clients, ytm signs in with a real browser and keeps that browser's YouTube
//! cookies. There are three ways in:
//!
//! - [`window`]: a Chromium window with a private profile that only ytm uses. Nothing else
//!   rotates that session, so it lasts.
//! - [`chromium`]: the session of the user's everyday browser profile. That browser keeps
//!   rotating its cookies, so ytm takes them again at each start.
//! - A cookies.txt file, for machines without a browser.
//!
//! The session is stored twice, both readable only by the user: in rustypipe's cache for API
//! calls, and as cookies.txt for yt-dlp.

mod chromium;
mod cookies;
mod window;

use rustypipe::client::{ClientType, RustyPipe};
use tokio::runtime::Handle;

use crate::paths::{self, Paths};
use crate::{Error, Result};
use cookies::Cookie;

pub(crate) struct Auth {
    rt: Handle,
    rp: RustyPipe,
    paths: Paths,
}

impl Auth {
    pub(crate) fn new(rt: Handle, rp: RustyPipe, paths: Paths) -> Self {
        Self { rt, rp, paths }
    }

    pub(crate) fn is_signed_in(&self) -> bool {
        self.rp.query().auth_enabled(ClientType::DesktopMusic)
    }

    pub(crate) fn sign_in_with_window(&self) -> Result<()> {
        let cookies = window::sign_in(&self.paths.sign_in_profile())?;
        self.store(&cookies::to_netscape(&cookies))?;
        paths::remove_if_exists(&self.paths.session_source())
    }

    pub(crate) fn sign_in_from_browser(&self, browser: &str) -> Result<()> {
        let cookies = chromium::youtube_cookies(browser)?;
        require_login(&cookies, browser)?;
        self.store(&cookies::to_netscape(&cookies))?;
        paths::write_private(&self.paths.session_source(), browser)
    }

    pub(crate) fn sign_in_with_cookies_txt(&self, cookies_txt: &str) -> Result<()> {
        self.store(cookies_txt)?;
        paths::remove_if_exists(&self.paths.session_source())
    }

    /// Takes the session again from the browser chosen at sign-in. Returns whether it did.
    pub(crate) fn refresh(&self) -> Result<bool> {
        let Ok(browser) = std::fs::read_to_string(self.paths.session_source()) else { return Ok(false) };
        self.sign_in_from_browser(browser.trim())?;
        Ok(true)
    }

    /// Forgets the session and the sign-in window's profile, so the next sign-in asks for an
    /// account again.
    pub(crate) fn sign_out(&self) -> Result<()> {
        // rustypipe reports an error when there is no session to remove, which is fine here.
        self.rt.block_on(self.rp.user_auth_remove_cookie()).ok();
        paths::remove_if_exists(&self.paths.cookies_txt())?;
        paths::remove_if_exists(&self.paths.session_source())?;
        paths::remove_if_exists(&self.paths.sign_in_profile())
    }

    /// rustypipe checks the cookies against youtube.com before it keeps them.
    fn store(&self, cookies_txt: &str) -> Result<()> {
        let youtube = cookies::youtube_only(cookies_txt);
        self.rt.block_on(self.rp.user_auth_set_cookie_txt(&youtube))?;
        paths::restrict_to_owner(&self.paths.rustypipe_cache())?;
        paths::write_private(&self.paths.cookies_txt(), &youtube)
    }
}

fn require_login(cookies: &[Cookie], browser: &str) -> Result<()> {
    if cookies.iter().any(|c| c.name == cookies::LOGIN_COOKIE) {
        Ok(())
    } else {
        Err(Error::SignIn(format!("{browser} is not signed in to YouTube")))
    }
}
