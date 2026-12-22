use thiserror::Error;

pub type Result<T, E = Error> = std::result::Result<T, E>;

#[derive(Debug, Error)]
pub enum Error {
    #[error("YouTube request failed: {0}")]
    YouTube(#[from] rustypipe::error::Error),
    #[error("HTTP request failed: {0}")]
    Http(#[from] reqwest::Error),
    #[error("library database: {0}")]
    Database(#[from] rusqlite::Error),
    #[error("mpv: {0}")]
    Player(String),
    #[error("yt-dlp: {0}")]
    YtDlp(String),
    #[error("no playable audio: {0}")]
    NoStream(String),
    #[error("YouTube JavaScript challenge: {0}")]
    Challenge(String),
    #[error("sign-in: {0}")]
    SignIn(String),
    #[error("YouTube no longer accepts the saved session; sign in again")]
    SessionExpired,
    #[error("system media controls: {0}")]
    MediaControls(String),
    #[error("{0}")]
    Action(String),
    #[error("no {0} directory")]
    NoDirectory(&'static str),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

impl Error {
    /// Whether the failure looks like no network connection, rather than YouTube refusing.
    pub fn is_offline(&self) -> bool {
        match self {
            Self::Http(err) => err.is_connect() || err.is_timeout() || offline_text(&err.to_string()),
            Self::YouTube(rustypipe::error::Error::Http(message)) => offline_text(message),
            Self::YtDlp(message) | Self::NoStream(message) => offline_text(message),
            _ => false,
        }
    }
}

fn offline_text(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "connect",
        "dns",
        "network",
        "unreachable",
        "timed out",
        "timeout",
        "offline",
        "failed to lookup",
        "temporary failure",
        "unable to download webpage",
        "failed to resolve",
        "could not resolve host",
        "no route to host",
        "error sending request",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

impl From<libmpv2::Error> for Error {
    fn from(err: libmpv2::Error) -> Self {
        Self::Player(err.to_string())
    }
}

impl From<tungstenite::Error> for Error {
    fn from(err: tungstenite::Error) -> Self {
        Self::SignIn(format!("browser DevTools connection: {err}"))
    }
}

impl From<serde_json::Error> for Error {
    fn from(err: serde_json::Error) -> Self {
        Self::SignIn(format!("browser DevTools reply: {err}"))
    }
}

#[cfg(windows)]
impl From<windows::core::Error> for Error {
    fn from(err: windows::core::Error) -> Self {
        Self::MediaControls(err.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_connection_failures_as_offline() {
        let dns = Error::YtDlp(
            "ERROR: Unable to download webpage: <urlopen error [Errno -3] Temporary failure in name resolution>".into(),
        );
        assert!(dns.is_offline());
        let refused = Error::YouTube(rustypipe::error::Error::Http("error sending request: connection refused".into()));
        assert!(refused.is_offline());
        let unavailable =
            Error::YouTube(rustypipe::error::Error::Extraction(rustypipe::error::ExtractionError::Unavailable {
                reason: Default::default(),
                msg: "bad".into(),
            }));
        assert!(!unavailable.is_offline());
        assert!(!Error::SignIn("sign in failed".into()).is_offline());
    }
}
