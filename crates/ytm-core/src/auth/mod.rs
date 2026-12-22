//! Sign-in through a real browser: Google blocks embedded web views and third-party OAuth.
//! Sessions are stored owner-only in rustypipe's cache (API calls) and cookies.txt (yt-dlp).
//! A cookies.txt file is the fallback when no browser is available.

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

    /// Forgets the session and browser profile, so the next sign-in asks for an account.
    pub(crate) fn sign_out(&self) -> Result<()> {
        self.rt.block_on(self.rp.user_auth_remove_cookie()).ok();
        paths::remove_if_exists(&self.paths.cookies_txt())?;
        paths::remove_if_exists(&self.paths.sign_in_profile())
    }

    /// rustypipe validates cookies against youtube.com before keeping them.
    fn store(&self, cookies_txt: &str) -> Result<()> {
        let youtube = cookies::youtube_only(cookies_txt);
        self.rt.block_on(self.rp.user_auth_set_cookie_txt(&youtube))?;
        paths::restrict_to_owner(&self.paths.rustypipe_cache())?;
        paths::write_private(&self.paths.cookies_txt(), &youtube)
    }
}
