//! Player requests direct to YouTube's internal API. Signed in, `web_music` returns Premium
//! formats without a PO token; signed out, `visionos` does for most visitor IDs.

use std::sync::LazyLock;
use std::time::{Duration, Instant};

use reqwest::header;
use rustypipe::client::{ClientType, RustyPipe};
use serde_json::{Value, json};
use tokio::runtime::Handle;
use url::Url;

use super::Stream;
use super::challenge::{Challenges, Player};
use crate::history::Tracking;
use crate::settings::AudioQuality;
use crate::{Error, Result};

/// Refresh this long before YouTube's expiry.
const EXPIRY_MARGIN: Duration = Duration::from_secs(5 * 60);

/// googlevideo.com refuses this client with any other user agent.
const VISIONOS_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_7_3) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
const VISIONOS_VERSION: &str = "1.02";
/// Range past the first MiB; needs a visitor exempt from PO tokens.
const PROBE_RANGE: &str = "bytes=1048576-1114111";

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(crate::client::http_client);

pub(super) struct Resolved {
    pub(super) stream: Stream,
    pub(super) tracking: Option<Tracking>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum AuthMode {
    SignedIn,
    SignedOut { fresh_visitor: bool },
}

pub(super) fn resolve(
    rt: &Handle,
    rp: &RustyPipe,
    challenges: &Challenges,
    track_id: &str,
    auth: AuthMode,
    quality: AudioQuality,
) -> Result<Resolved> {
    let player = challenges.player()?;
    let body = player_body(track_id, player.sts);
    let (response, url, user_agent, tracking) = match auth {
        AuthMode::SignedIn => {
            let query = rp.query().authenticated();
            let raw = rt.block_on(query.raw(ClientType::DesktopMusic, "player", &body))?;
            let response = parse_response(track_id, &raw)?;
            let url = playable_url(&player, challenges, track_id, &response, quality)?;
            let user_agent = query.user_agent(ClientType::DesktopMusic).into_owned();
            let tracking = Tracking::from_player_response(&response);
            (response, url, user_agent, tracking)
        }
        AuthMode::SignedOut { fresh_visitor } => {
            let (response, url) = signed_out(rt, rp, challenges, &player, track_id, &body, quality, fresh_visitor)?;
            (response, url, VISIONOS_UA.to_owned(), None)
        }
    };

    let lifetime = response["streamingData"]["expiresInSeconds"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .map_or(Duration::from_secs(6 * 60 * 60), Duration::from_secs);
    let loudness = response["playerConfig"]["audioConfig"]["loudnessDb"].as_f64().unwrap_or(0.0);
    Ok(Resolved {
        stream: Stream {
            url: url.into(),
            user_agent: Some(user_agent),
            // Turn loud tracks down like YouTube; never boost quiet ones.
            gain_db: -loudness.max(0.0),
            expires: Instant::now() + lifetime.saturating_sub(EXPIRY_MARGIN),
        },
        tracking,
    })
}

/// Fetches playback tracking URLs for tracks served from disk without a player request.
pub(super) fn fetch_tracking(
    rt: &Handle,
    rp: &RustyPipe,
    challenges: &Challenges,
    track_id: &str,
) -> Result<Option<Tracking>> {
    let player = challenges.player()?;
    let body = player_body(track_id, player.sts);
    let raw = rt.block_on(rp.query().authenticated().raw(ClientType::DesktopMusic, "player", &body))?;
    let response = parse_response(track_id, &raw)?;
    Ok(Tracking::from_player_response(&response))
}

fn player_body(track_id: &str, sts: u32) -> Value {
    json!({
        "videoId": track_id,
        "playbackContext": { "contentPlaybackContext": {
            "signatureTimestamp": sts,
            "html5Preference": "HTML5_PREF_WANTS",
        }},
        "contentCheckOk": true,
        "racyCheckOk": true,
    })
}

fn parse_response(track_id: &str, raw: &str) -> Result<Value> {
    serde_json::from_str(raw).map_err(|err| no_stream(track_id, &format!("unreadable player response: {err}")))
}

/// Playable URL from a player response, with challenges answered.
fn playable_url(
    player: &Player,
    challenges: &Challenges,
    track_id: &str,
    response: &Value,
    quality: AudioQuality,
) -> Result<Url> {
    let status = &response["playabilityStatus"];
    if status["status"] != "OK" {
        let reason = status["reason"].as_str().or(status["status"].as_str()).unwrap_or("not playable");
        return Err(no_stream(track_id, reason));
    }
    let format = best_audio(&response["streamingData"]["adaptiveFormats"], quality)
        .ok_or_else(|| no_stream(track_id, "no audio formats"))?;
    let (url, signature) = format_url(format).ok_or_else(|| no_stream(track_id, "format has no URL"))?;
    let throttle = url.query_pairs().find(|(k, _)| k == "n").map(|(_, v)| v.into_owned());

    let (n, sig) = challenges.solve(
        player,
        throttle.iter().cloned().collect(),
        signature.iter().map(|s| s.challenge.clone()).collect(),
    )?;
    Ok(answer(url, n.first(), signature.as_ref().zip(sig.first())))
}

/// Unauthenticated `visionos` client, which needs no PO token for most visitor IDs.
#[allow(clippy::too_many_arguments)]
fn signed_out(
    rt: &Handle,
    rp: &RustyPipe,
    challenges: &Challenges,
    player: &Player,
    track_id: &str,
    body: &Value,
    quality: AudioQuality,
    fresh_visitor: bool,
) -> Result<(Value, Url)> {
    let visitor = rt.block_on(rp.query().get_visitor_data(fresh_visitor))?;
    let response = rt.block_on(fetch_visionos(track_id, &visitor, body))?;
    let url = playable_url(player, challenges, track_id, &response, quality)?;
    Ok((response, url))
}

async fn fetch_visionos(track_id: &str, visitor: &str, body: &Value) -> Result<Value> {
    let context = json!({
        "client": {
            "clientName": "VISIONOS",
            "clientVersion": VISIONOS_VERSION,
            "deviceMake": "Apple",
            "deviceModel": "RealityDevice17,1",
            "userAgent": VISIONOS_UA,
            "osName": "visionOS",
            "osVersion": "26.5.23O471",
            "hl": "en",
            "gl": "US",
            "visitorData": visitor,
        },
    });
    let mut request = body.clone();
    request["context"] = context;
    let raw = HTTP
        .post("https://www.youtube.com/youtubei/v1/player?prettyPrint=false")
        .header(header::USER_AGENT, VISIONOS_UA)
        .header("X-YouTube-Client-Name", "101")
        .header("X-YouTube-Client-Version", VISIONOS_VERSION)
        .header("X-Goog-Visitor-Id", visitor)
        .header(header::ORIGIN, "https://www.youtube.com")
        .json(&request)
        .send()
        .await?
        .error_for_status()?
        .text()
        .await?;
    parse_response(track_id, &raw)
}

fn probe_range(url: &Url) -> String {
    url.query_pairs()
        .find(|(key, _)| key == "clen")
        .and_then(|(_, value)| value.parse::<u64>().ok())
        .filter(|total| *total > 1)
        .map(|total| format!("bytes={}-{}", total - 1, total - 1))
        .unwrap_or_else(|| PROBE_RANGE.to_owned())
}

/// Checks that a stream URL serves a range at its end. Used off the playback critical path.
pub(super) async fn probe_stream(http: &reqwest::Client, url: &str, user_agent: Option<&str>) -> bool {
    let range = match Url::parse(url) {
        Ok(parsed) => probe_range(&parsed),
        Err(_) => PROBE_RANGE.to_owned(),
    };
    let response = send_probe(http, url, user_agent, &range).await;
    match response {
        Ok(response) if response.status() == reqwest::StatusCode::PARTIAL_CONTENT => true,
        Ok(response) if response.status() == reqwest::StatusCode::RANGE_NOT_SATISFIABLE => {
            send_probe(http, url, user_agent, PROBE_RANGE)
                .await
                .is_ok_and(|response| response.status() == reqwest::StatusCode::PARTIAL_CONTENT)
        }
        _ => false,
    }
}

async fn send_probe(
    http: &reqwest::Client,
    url: &str,
    user_agent: Option<&str>,
    range: &str,
) -> reqwest::Result<reqwest::Response> {
    let mut request = http.get(url).header(header::RANGE, range);
    if let Some(user_agent) = user_agent {
        request = request.header(header::USER_AGENT, user_agent);
    }
    request.send().await
}

fn no_stream(track_id: &str, reason: &str) -> Error {
    Error::NoStream(format!("{track_id}: {reason}"))
}

/// Picks audio format by quality: Auto = highest bitrate; High/774, Normal/251, Data saver/249.
fn best_audio(formats: &Value, quality: AudioQuality) -> Option<&Value> {
    let audio: Vec<&Value> = formats
        .as_array()?
        .iter()
        .filter(|f| f["mimeType"].as_str().is_some_and(|m| m.starts_with("audio/")))
        .collect();
    let preferred: &[u64] = match quality {
        AudioQuality::Auto => &[],
        AudioQuality::High => &[774, 141],
        AudioQuality::Normal => &[251, 140],
        AudioQuality::DataSaver => &[249, 250],
    };
    for itag in preferred {
        if let Some(format) = audio.iter().find(|f| f["itag"].as_u64() == Some(*itag)) {
            return Some(format);
        }
    }
    if quality == AudioQuality::DataSaver {
        audio.into_iter().min_by_key(|f| f["bitrate"].as_u64().unwrap_or(u64::MAX))
    } else {
        audio.into_iter().max_by_key(|f| f["bitrate"].as_u64().unwrap_or(0))
    }
}

/// Signature challenge and the query parameter for its answer.
struct SignatureChallenge {
    challenge: String,
    param: String,
}

/// Format has a plain `url` or a `signatureCipher` with URL and challenge.
fn format_url(format: &Value) -> Option<(Url, Option<SignatureChallenge>)> {
    if let Some(url) = format["url"].as_str() {
        return Some((Url::parse(url).ok()?, None));
    }
    let cipher = format["signatureCipher"].as_str()?;
    let fields: Vec<(String, String)> = url::form_urlencoded::parse(cipher.as_bytes()).into_owned().collect();
    let field = |name: &str| fields.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let url = Url::parse(&field("url")?).ok()?;
    let signature =
        SignatureChallenge { challenge: field("s")?, param: field("sp").unwrap_or_else(|| "signature".into()) };
    Some((url, Some(signature)))
}

/// Puts answers into the URL: `n` replaced and signature added.
fn answer(url: Url, n: Option<&String>, signature: Option<(&SignatureChallenge, &String)>) -> Url {
    let mut answered = url.clone();
    {
        let mut query = answered.query_pairs_mut();
        query.clear();
        for (key, value) in url.query_pairs() {
            match (key.as_ref(), n) {
                ("n", Some(n)) => query.append_pair("n", n),
                _ => query.append_pair(&key, &value),
            };
        }
        if let Some((challenge, answer)) = signature {
            query.append_pair(&challenge.param, answer);
        }
    }
    answered
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probes_the_last_byte_when_the_total_size_is_known() {
        let sized = Url::parse("https://r1.googlevideo.com/videoplayback?clen=4946180&mime=audio%2Fwebm").unwrap();
        assert_eq!(probe_range(&sized), "bytes=4946179-4946179");
        let no_size = Url::parse("https://r1.googlevideo.com/videoplayback?mime=audio%2Fwebm").unwrap();
        assert_eq!(probe_range(&no_size), PROBE_RANGE);
    }

    #[test]
    fn picks_the_best_audio_format() {
        let formats = json!([
            { "itag": 137, "mimeType": "video/mp4", "bitrate": 4000000 },
            { "itag": 251, "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 133000 },
            { "itag": 774, "mimeType": "audio/webm; codecs=\"opus\"", "bitrate": 264000 },
            { "itag": 140, "mimeType": "audio/mp4", "bitrate": 130000 },
        ]);
        assert_eq!(best_audio(&formats, AudioQuality::Auto).unwrap()["itag"], 774);
        assert_eq!(best_audio(&formats, AudioQuality::High).unwrap()["itag"], 774);
        assert_eq!(best_audio(&formats, AudioQuality::Normal).unwrap()["itag"], 251);
    }

    #[test]
    fn each_quality_preference_picks_its_own_itag() {
        let formats = json!([
            { "itag": 137, "mimeType": "video/mp4", "bitrate": 4000000 },
            { "itag": 251, "mimeType": "audio/webm", "bitrate": 133000 },
            { "itag": 774, "mimeType": "audio/webm", "bitrate": 264000 },
            { "itag": 141, "mimeType": "audio/mp4", "bitrate": 258000 },
            { "itag": 140, "mimeType": "audio/mp4", "bitrate": 130000 },
            { "itag": 250, "mimeType": "audio/webm", "bitrate": 70000 },
            { "itag": 249, "mimeType": "audio/webm", "bitrate": 50000 },
        ]);
        assert_eq!(best_audio(&formats, AudioQuality::Auto).unwrap()["itag"], 774);
        assert_eq!(best_audio(&formats, AudioQuality::High).unwrap()["itag"], 774);
        assert_eq!(best_audio(&formats, AudioQuality::Normal).unwrap()["itag"], 251);
        assert_eq!(best_audio(&formats, AudioQuality::DataSaver).unwrap()["itag"], 249);

        let premium_aac_only = json!([
            { "itag": 141, "mimeType": "audio/mp4", "bitrate": 258000 },
            { "itag": 251, "mimeType": "audio/webm", "bitrate": 133000 },
        ]);
        assert_eq!(best_audio(&premium_aac_only, AudioQuality::High).unwrap()["itag"], 141);
        assert_eq!(best_audio(&premium_aac_only, AudioQuality::Normal).unwrap()["itag"], 251);

        let signed_out = json!([
            { "itag": 251, "mimeType": "audio/webm", "bitrate": 133000 },
            { "itag": 140, "mimeType": "audio/mp4", "bitrate": 130000 },
            { "itag": 249, "mimeType": "audio/webm", "bitrate": 50000 },
        ]);
        assert_eq!(best_audio(&signed_out, AudioQuality::High).unwrap()["itag"], 251);
        assert_eq!(best_audio(&signed_out, AudioQuality::Normal).unwrap()["itag"], 251);
        assert_eq!(best_audio(&signed_out, AudioQuality::DataSaver).unwrap()["itag"], 249);

        let no_preferred_low = json!([
            { "itag": 140, "mimeType": "audio/mp4", "bitrate": 130000 },
            { "itag": 251, "mimeType": "audio/webm", "bitrate": 133000 },
        ]);
        assert_eq!(best_audio(&no_preferred_low, AudioQuality::DataSaver).unwrap()["itag"], 140);

        assert!(best_audio(&json!([]), AudioQuality::Auto).is_none());
        assert!(best_audio(&json!([{ "itag": 137, "mimeType": "video/mp4" }]), AudioQuality::High).is_none());
    }

    #[test]
    fn answers_both_challenges() {
        let format = json!({ "signatureCipher": "s=SIG%3D&sp=sig&url=https%3A%2F%2Fr1.googlevideo.com%2Fvideoplayback%3Fitag%3D251%26n%3DTHROTTLE%26mime%3Daudio%252Fwebm" });
        let (url, signature) = format_url(&format).unwrap();
        let signature = signature.unwrap();
        assert_eq!((signature.challenge.as_str(), signature.param.as_str()), ("SIG=", "sig"));
        let answered = answer(url, Some(&"FAST".to_owned()), Some((&signature, &"OK".to_owned())));
        let pairs: Vec<_> = answered.query_pairs().map(|(k, v)| format!("{k}={v}")).collect();
        assert_eq!(pairs, ["itag=251", "n=FAST", "mime=audio/webm", "sig=OK"]);
    }

    #[test]
    #[ignore = "uses the network"]
    fn signed_out_stream_answers_ranges() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let _guard = rt.enter();
        let dir = std::env::temp_dir().join(format!("ytm-innertube-test-{}", std::process::id()));
        let storage = dir.join("rustypipe");
        let cache = dir.join("challenges");
        std::fs::create_dir_all(&storage).unwrap();
        let rp = RustyPipe::builder().storage_dir(&storage).no_botguard().build().unwrap();
        let challenges = Challenges::new(rt.handle().clone(), crate::client::http_client(), cache);
        let stream = resolve(
            &rt.handle().clone(),
            &rp,
            &challenges,
            "fa5IWHDbftI",
            AuthMode::SignedOut { fresh_visitor: false },
            AudioQuality::Auto,
        )
        .unwrap()
        .stream;
        assert!(stream.url.contains("itag=251"));
        let status = rt.block_on(async {
            HTTP.get(&stream.url)
                .header(header::USER_AGENT, stream.user_agent.as_deref().unwrap_or(VISIONOS_UA))
                .header(header::RANGE, PROBE_RANGE)
                .send()
                .await
                .unwrap()
                .status()
        });
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(status, reqwest::StatusCode::PARTIAL_CONTENT);
    }
}
