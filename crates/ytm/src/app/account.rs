use super::{LibraryTab, State, spawn};

#[derive(Default)]
pub(crate) struct Account {
    pub(crate) signed_in: bool,
    /// The sign-in window is open.
    pub(crate) signing_in: bool,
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
                        s.show_library(LibraryTab::Liked);
                        s.handle.focus();
                    }
                    Err(err) => s.error = Some(format!("Sign-in failed: {err}")),
                }
            });
        });
    }

    pub(crate) fn sign_out(&mut self) {
        let Some(client) = self.client() else { return };
        self.account.signed_in = false;
        self.show_library(LibraryTab::Recent);
        let handle = self.handle.clone();
        spawn("ytm-sign-out", move || {
            if let Err(err) = client.sign_out() {
                handle.update(move |s, _| s.error = Some(format!("Sign-out failed: {err}")));
            }
        });
    }

    /// A session taken from a browser goes stale as that browser rotates it.
    pub(super) fn refresh_session(&self) {
        let Some(client) = self.client() else { return };
        spawn("ytm-refresh-session", move || {
            if let Err(err) = client.refresh_session() {
                eprintln!("ytm: could not refresh the session: {err}");
            }
        });
    }
}
