use std::time::{Duration, Instant};

use rustypipe::client::RustyPipe;
use rustypipe::param::StreamFilter;
use tokio::runtime::Handle;

use super::Stream;
use crate::{Error, Result};

/// Refresh URLs this long before YouTube says they expire.
const EXPIRY_MARGIN: Duration = Duration::from_secs(5 * 60);

/// Without a valid PO token, googlevideo.com serves only this much of a stream.
const UNTOKENED_LIMIT: u64 = 1 << 20;

pub(super) fn resolve(rt: &Handle, rp: &RustyPipe, http: &reqwest::Client, track_id: &str) -> Result<Stream> {
    let query = rp.query();
    let player = rt.block_on(query.player(track_id))?;
    let audio = player
        .select_audio_stream(&StreamFilter::default())
        .ok_or_else(|| Error::NoStream(format!("rustypipe found no audio stream for {track_id}")))?;
    let user_agent = query.user_agent(player.client_type).into_owned();
    check_past_untokened_limit(rt, http, &audio.url, &user_agent, audio.size)?;
    let lifetime = Duration::from_secs(player.expires_in_seconds.into());
    Ok(Stream {
        url: audio.url.clone(),
        user_agent: Some(user_agent),
        gain_db: audio.loudness_db.map_or(0.0, |db| -f64::from(db.max(0.0))),
        expires: Instant::now() + lifetime.saturating_sub(EXPIRY_MARGIN),
    })
}

/// A URL without a PO token resolves and starts playing, then fails after the first MiB. Ask for
/// one byte past that limit to find out before playback does.
fn check_past_untokened_limit(
    rt: &Handle,
    http: &reqwest::Client,
    url: &str,
    user_agent: &str,
    size: u64,
) -> Result<()> {
    if size <= UNTOKENED_LIMIT {
        return Ok(());
    }
    let request = http
        .get(url)
        .header(reqwest::header::USER_AGENT, user_agent)
        .header(reqwest::header::RANGE, format!("bytes={UNTOKENED_LIMIT}-{UNTOKENED_LIMIT}"));
    let status = rt.block_on(request.send())?.status();
    if status.is_success() {
        Ok(())
    } else {
        Err(Error::NoStream(format!("stream URL rejected past the first MiB ({status}); no PO token?")))
    }
}
