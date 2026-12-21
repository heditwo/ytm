use std::path::Path;
use std::time::{Duration, Instant};

use super::Stream;
use crate::process;
use crate::{Error, Result};

/// yt-dlp does not report expiry; YouTube's URLs last about six hours.
const ASSUMED_LIFETIME: Duration = Duration::from_secs(60 * 60);

/// `session_cookies` makes yt-dlp use the user's account, so Premium gets format 774 (Opus,
/// about 256 kbps). yt-dlp also writes the session back as YouTube rotates it.
pub(super) fn resolve(track_id: &str, session_cookies: Option<&Path>) -> Result<Stream> {
    let mut command = process::helper("yt-dlp");
    command.args(["--format", "bestaudio", "--get-url", "--no-warnings", "--no-playlist"]);
    // YouTube gates streams behind a JavaScript challenge, which yt-dlp runs in Deno. Packaged
    // builds ship Deno next to ytm; elsewhere yt-dlp finds a runtime on PATH. QuickJS would be
    // 2 MB instead of 100, but takes about 15 s per track against Deno's 5.
    if let Some(deno) = process::bundled("deno") {
        command.arg("--js-runtimes").arg(format!("deno:{}", deno.display()));
    }
    if let Some(cookies) = session_cookies {
        command.arg("--cookies").arg(cookies);
    }
    let output = command.arg(format!("https://music.youtube.com/watch?v={track_id}")).output()?;
    if !output.status.success() {
        return Err(Error::YtDlp(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    let url = String::from_utf8_lossy(&output.stdout).lines().next().unwrap_or_default().to_owned();
    if url.is_empty() {
        return Err(Error::YtDlp(format!("no URL for {track_id}")));
    }
    Ok(Stream { url, user_agent: None, gain_db: 0.0, expires: Instant::now() + ASSUMED_LIFETIME })
}
