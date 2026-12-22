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
    #[error("system media controls: {0}")]
    MediaControls(String),
    #[error("{0}")]
    Action(String),
    #[error("no {0} directory")]
    NoDirectory(&'static str),
    #[error(transparent)]
    Io(#[from] std::io::Error),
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
