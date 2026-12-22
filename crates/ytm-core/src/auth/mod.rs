//! Signing in to YouTube Music.
//!
//! YouTube Music has no public API and no OAuth that third-party clients can still use: Google
//! turned off the TV device-code flow for them and blocks sign-in inside embedded web views. So,
//! like other desktop clients, ytm signs in through a real browser and keeps its YouTube cookies.
//!
//! On every platform that browser is a [`window`] with a private profile that only ytm uses.
//! Nothing else rotates that session, so it lasts, and signing in again later takes one click
//! because Google remembers the account. Reading the user's everyday browser profile instead does
//! not port: Chrome and Edge on Windows bind their cookies to the browser itself.
//!
//! A cookies.txt file is the fallback for machines without a browser.
//!
//! The session is stored twice, both owner-only: in rustypipe's cache for API calls, and as
//! cookies.txt for yt-dlp.

mod browser;
mod cookies;
mod window;
mod window_title;

use rustypipe::client::{ClientType, RustyPipe};
use tokio::runtime::Handle;

use crate::Result;
use crate::paths::{self, Paths};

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
        self.store(&cookies::to_netscape(&cookies))
    }

    pub(crate) fn sign_in_with_cookies_txt(&self, cookies_txt: &str) -> Result<()> {
        self.store(cookies_txt)
    }

    /// Forgets the session and the sign-in window's profile, so the next sign-in asks for an
    /// account again.
    pub(crate) fn sign_out(&self) -> Result<()> {
        // rustypipe reports an error when there is no session to remove, which is fine here.
        self.rt.block_on(self.rp.user_auth_remove_cookie()).ok();
        paths::remove_if_exists(&self.paths.cookies_txt())?;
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
