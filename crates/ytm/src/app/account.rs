use super::{LibraryTab, Page, State, spawn};

#[derive(Default)]
pub(crate) struct Account {
    pub(crate) signed_in: bool,
    /// The core confirmed the stored session expired; show the message once.
    pub(crate) session_expired: bool,
    pub(crate) signing_in: bool,
    /// Bumped so older account work can tell it is stale.
    pub(crate) generation: u64,
}

impl Account {
    /// Returns true only for the first expiry, so the message is shown once.
    pub(crate) fn mark_session_expired(&mut self) -> bool {
        let first = !self.session_expired;
        self.signed_in = false;
        self.session_expired = true;
        first
    }
}

impl State {
    pub(crate) fn sign_in(&mut self) {
        let Some(client) = self.client() else { return };
        if self.account.signing_in {
            return;
        }
        self.account.signing_in = true;
        self.error = None;
        let handle = self.handle.clone();
        spawn("ytm-sign-in", move || {
            let signed_in = client.sign_in_with_window();
            handle.update(move |s, _| {
                s.account.signing_in = false;
                match signed_in {
                    Ok(()) => {
                        s.account.signed_in = true;
                        s.account.session_expired = false;
                        s.account.generation = s.account.generation.wrapping_add(1);
                        s.show_library(LibraryTab::Liked);
                        s.refresh_saved_collections();
                        s.clear_liked_state();
                        s.refresh_liked_cache();
                        s.home.invalidate();
                        s.ensure_home();
                        s.check_handoff();
                        s.handle.focus();
                    }
                    Err(err) => s.error = Some(format!("Couldn't sign in: {err}")),
                }
            });
        });
    }

    pub(crate) fn sign_out(&mut self) {
        let Some(client) = self.client() else { return };
        self.account.signed_in = false;
        self.account.session_expired = false;
        self.account.generation = self.account.generation.wrapping_add(1);
        self.handoff.cancel();
        self.browse.set_liked_cache(Vec::new());
        self.clear_liked_state();
        self.refresh_saved_collections();
        self.library_page.clear();
        if matches!(self.nav.page, Page::Liked | Page::Library | Page::Collection(_)) {
            self.navigate(Page::Home);
        }
        let handle = self.handle.clone();
        spawn("ytm-sign-out", move || {
            let result = client.sign_out();
            handle.update(move |s, _| match result {
                Ok(()) => {
                    s.home.invalidate();
                    s.ensure_home();
                }
                Err(err) => s.error = Some(format!("Couldn't sign out: {err}")),
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiry_message_is_shown_only_once() {
        let mut account = Account::default();
        assert!(account.mark_session_expired());
        assert!(!account.signed_in);
        assert!(!account.mark_session_expired());
        assert!(!account.mark_session_expired());
    }
}
