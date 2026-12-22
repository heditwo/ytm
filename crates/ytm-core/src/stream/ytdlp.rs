use std::path::Path;
use std::time::{Duration, Instant};

use super::Stream;
use crate::process;
use crate::{Error, Result};

/// yt-dlp does not report expiry; YouTube's URLs last about six hours.
const ASSUMED_LIFETIME: Duration = Duration::from_secs(60 * 60);
/// Longest yt-dlp may take before it is killed.
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(30);

/// `session_cookies` makes yt-dlp use the user's account, so Premium gets format 774 (Opus,
/// about 256 kbps). yt-dlp also writes the session back as YouTube rotates it.
/// `js_runtimes` are yt-dlp `--js-runtimes` values, fastest first.
pub(super) fn resolve(track_id: &str, session_cookies: Option<&Path>, js_runtimes: &[String]) -> Result<Stream> {
    let mut command = process::helper("yt-dlp");
    command.args(["--format", "bestaudio", "--get-url", "--no-warnings", "--no-playlist"]);
    // yt-dlp needs a JavaScript runtime for YouTube's challenges. Give it the same validated
    // runtimes ytm uses, instead of relying on its default of Deno alone.
    if !js_runtimes.is_empty() {
        command.arg("--no-js-runtimes");
        for runtime in js_runtimes {
            command.arg("--js-runtimes").arg(runtime);
        }
    }
    if let Some(cookies) = session_cookies {
        command.arg("--cookies").arg(cookies);
    }
    command.arg(format!("https://music.youtube.com/watch?v={track_id}"));
    let output = process::output_with_timeout(&mut command, RESOLVE_TIMEOUT)
        .map_err(|err| Error::YtDlp(format!("yt-dlp failed: {err}")))?;
    if !output.status.success() {
        return Err(Error::YtDlp(String::from_utf8_lossy(&output.stderr).trim().to_owned()));
    }
    let url = String::from_utf8_lossy(&output.stdout).lines().next().unwrap_or_default().to_owned();
    if url.is_empty() {
        return Err(Error::YtDlp(format!("no URL for {track_id}")));
    }
    Ok(Stream { url, user_agent: None, gain_db: 0.0, expires: Instant::now() + ASSUMED_LIFETIME })
}
