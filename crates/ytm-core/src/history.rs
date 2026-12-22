//! Reporting plays to YouTube, so the phone's YouTube Music history shows them too.
//!
//! YouTube's web player sends two stats requests per play: a playback ping when a track starts,
//! from `playbackTracking.videostatsPlaybackUrl`, and a watchtime ping when it ends or is skipped
//! after a while, from `videostatsWatchtimeUrl`. Both use the same `cpn` play token, and `c=WEB_REMIX`
//! marks the play as YouTube Music. The URLs come from the signed-in player response.

use std::collections::hash_map::RandomState;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::path::Path;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::header;
use serde_json::Value;
use url::Url;

use crate::{Error, Result};

/// The alphabet of the 16 character client play token (`cpn`).
const CPN_ALPHABET: &[u8; 64] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_";
const CPN_LENGTH: usize = 16;
/// A skip before this many seconds does not count as a play in YouTube history.
pub(crate) const MIN_WATCH_SECONDS: f64 = 30.0;
const REPORT_UA: &str = "Mozilla/5.0 (X11; Linux x86_64; rv:128.0) Gecko/20100101 Firefox/128.0";
const MUSIC_ORIGIN: &str = "https://music.youtube.com";

static CPN_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Playback and watchtime stats URLs from a player response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Tracking {
    playback_url: Url,
    watchtime_url: Url,
}

/// Whether a stats URL may receive the session cookie: HTTPS on YouTube's own hosts only.
fn allowed_stats_url(url: &Url) -> bool {
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if url.port().is_some_and(|port| port != 443) {
        return false;
    }
    let Some(host) = url.host_str() else { return false };
    let host = host.to_ascii_lowercase();
    host == "youtube.com" || host.ends_with(".youtube.com")
}

impl Tracking {
    pub(crate) fn from_player_response(response: &Value) -> Option<Self> {
        let tracking = &response["playbackTracking"];
        let base = |key: &str| {
            tracking[key]["baseUrl"].as_str().and_then(|url| Url::parse(url).ok()).filter(allowed_stats_url)
        };
        Some(Self { playback_url: base("videostatsPlaybackUrl")?, watchtime_url: base("videostatsWatchtimeUrl")? })
    }

    /// A duration hint stored on the stats URL by the player response, in seconds.
    fn length(&self) -> Option<f64> {
        query_f64(&self.playback_url, "len")
    }

    /// The last moment of the track that counts as watching it to the end.
    fn last_moment(&self) -> f64 {
        (self.length().unwrap_or(1.5) - 1.0).max(0.0)
    }

    /// The URL to signal that this track started playing.
    pub(crate) fn playback_ping_url(&self, cpn: &str) -> Url {
        let cmt = fmt_seconds(self.last_moment());
        with_params(
            &self.playback_url,
            &[
                ("ver", "2".to_owned()),
                ("c", "WEB_REMIX".to_owned()),
                ("cpn", cpn.to_owned()),
                ("cmt", cmt),
                ("el", "detailpage".to_owned()),
            ],
        )
    }

    /// The URL to signal how much of this track was watched.
    pub(crate) fn watchtime_ping_url(&self, cpn: &str, seconds_played: f64, real_time: f64) -> Url {
        let end = fmt_seconds(self.watched_moment(seconds_played));
        let real = fmt_seconds(real_time.max(seconds_played));
        with_params(
            &self.watchtime_url,
            &[
                ("ver", "2".to_owned()),
                ("c", "WEB_REMIX".to_owned()),
                ("cpn", cpn.to_owned()),
                ("cmt", end.clone()),
                ("el", "detailpage".to_owned()),
                ("st", "0".to_owned()),
                ("et", end),
                ("rt", real),
            ],
        )
    }

    pub(crate) fn should_send_watchtime(&self, seconds_played: f64) -> bool {
        if seconds_played >= MIN_WATCH_SECONDS {
            return true;
        }
        self.length().is_some_and(|len| seconds_played > 0.0 && seconds_played >= len - 1.0)
    }

    fn watched_moment(&self, seconds_played: f64) -> f64 {
        let seconds = seconds_played.max(0.0);
        match self.length() {
            Some(len) if seconds >= len - 1.0 => (len - 1.0).max(0.0),
            _ => seconds,
        }
    }
}

/// A fresh client play token: 16 random characters from YouTube's alphabet.
pub(crate) fn new_cpn() -> String {
    let mut cpn = String::with_capacity(CPN_LENGTH);
    while cpn.len() < CPN_LENGTH {
        let mut hasher = RandomState::new().build_hasher();
        hasher.write_u64(CPN_COUNTER.fetch_add(1, Ordering::Relaxed));
        hasher.write_u128(SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
        hasher.write_u32(std::process::id());
        let mut bits = hasher.finish();
        for _ in 0..8 {
            if cpn.len() == CPN_LENGTH {
                break;
            }
            cpn.push(CPN_ALPHABET[(bits & 63) as usize] as char);
            bits >>= 8;
        }
    }
    cpn
}

/// Overwrites tracking parameters on a stats URL without keeping duplicate keys.
fn with_params(base: &Url, params: &[(&str, String)]) -> Url {
    let mut existing: Vec<(String, String)> = base
        .query_pairs()
        .filter(|(key, _)| !params.iter().any(|(name, _)| name == key))
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    existing.extend(params.iter().map(|(key, value)| ((*key).to_owned(), value.clone())));
    let mut url = base.clone();
    url.set_query(None);
    url.query_pairs_mut().extend_pairs(existing);
    url
}

fn query_f64(url: &Url, name: &str) -> Option<f64> {
    url.query_pairs().find(|(key, _)| key == name)?.1.parse().ok()
}

fn fmt_seconds(seconds: f64) -> String {
    let text = format!("{seconds:.3}");
    let trimmed = text.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() || trimmed == "-0" { "0".to_owned() } else { trimmed.to_owned() }
}

/// The feedback token of the `Remove from history` menu item for the newest history entry of
/// `track_id`, from a raw `FEmusic_history` browse response.
pub(crate) fn remove_feedback_token(raw: &str, track_id: &str) -> Option<String> {
    let response: Value = serde_json::from_str(raw).ok()?;
    let sections = history_sections(&response)?;
    for item in sections.iter().flat_map(|section| {
        section.pointer("/musicShelfRenderer/contents").and_then(Value::as_array).into_iter().flatten()
    }) {
        let Some(renderer) = item.get("musicResponsiveListItemRenderer") else { continue };
        let id = renderer
            .pointer("/playlistItemData/videoId")
            .and_then(Value::as_str)
            .or_else(|| renderer.pointer("/navigationEndpoint/watchEndpoint/videoId").and_then(Value::as_str));
        if id != Some(track_id) {
            continue;
        }
        return remove_token_from_renderer(renderer);
    }
    None
}

fn history_sections(response: &Value) -> Option<&[Value]> {
    let single = response
        .pointer("/contents/singleColumnBrowseResultsRenderer/tabs/0/tabRenderer/content/sectionListRenderer/contents");
    let double =
        response.pointer("/contents/twoColumnBrowseResultsRenderer/secondaryContents/sectionListRenderer/contents");
    single.or(double)?.as_array().map(Vec::as_slice)
}

fn remove_token_from_renderer(renderer: &Value) -> Option<String> {
    let items = renderer.pointer("/menu/menuRenderer/items")?.as_array()?;
    items.iter().find_map(|item| {
        let menu_item = item.get("menuServiceItemRenderer")?;
        let is_remove = menu_item.pointer("/icon/iconType").and_then(Value::as_str) == Some("REMOVE_FROM_HISTORY")
            || menu_text(menu_item).is_some_and(|text| text.eq_ignore_ascii_case("Remove from history"));
        if !is_remove {
            return None;
        }
        let token = menu_item.pointer("/serviceEndpoint/feedbackEndpoint/feedbackToken").and_then(Value::as_str)?;
        (!token.is_empty()).then(|| token.to_owned())
    })
}

fn menu_text(menu_item: &Value) -> Option<&str> {
    menu_item
        .pointer("/text/runs/0/text")
        .and_then(Value::as_str)
        .or_else(|| menu_item.pointer("/text/simpleText").and_then(Value::as_str))
}

/// The Netscape cookie header YouTube expects, or `None` if the file has no YouTube cookies.
pub(crate) fn cookie_header(cookies_txt: &Path) -> Option<String> {
    netscape_cookie_header(&fs::read_to_string(cookies_txt).ok()?)
}

fn netscape_cookie_header(raw: &str) -> Option<String> {
    let mut pairs = Vec::new();
    for line in raw.lines() {
        let line = line.strip_prefix("#HttpOnly_").unwrap_or(line);
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 7 {
            continue;
        }
        // The same cookies rustypipe sends: the shared .youtube.com ones, root path.
        if fields[0] != ".youtube.com" || !fields[1].eq_ignore_ascii_case("true") || fields[2] != "/" {
            continue;
        }
        let (name, value) = (fields[5], fields[6]);
        if !name.is_empty() {
            pairs.push(format!("{name}={value}"));
        }
    }
    (!pairs.is_empty()).then(|| pairs.join("; "))
}

static PING_CLIENT: OnceLock<reqwest::Client> = OnceLock::new();

fn ping_client() -> Result<&'static reqwest::Client> {
    if let Some(client) = PING_CLIENT.get() {
        return Ok(client);
    }
    let client = reqwest::ClientBuilder::new()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(15))
        .build()?;
    Ok(PING_CLIENT.get_or_init(|| client))
}

/// Sends one stats request with the session cookies, only to an allowed HTTPS YouTube URL.
/// Redirects are never followed so the cookie cannot leave that host.
pub(crate) async fn send_ping(
    _http: &reqwest::Client,
    url: &Url,
    cookie: &str,
    user_agent: &str,
) -> Result<reqwest::StatusCode> {
    if !allowed_stats_url(url) {
        return Err(Error::Action(format!("refusing to send session cookies to untrusted URL: {url}")));
    }
    let response = ping_client()?
        .get(url.as_str())
        .header(header::USER_AGENT, if user_agent.is_empty() { REPORT_UA } else { user_agent })
        .header(header::COOKIE, cookie)
        .header(header::ORIGIN, MUSIC_ORIGIN)
        .header(header::REFERER, format!("{MUSIC_ORIGIN}/"))
        .send()
        .await?;
    Ok(response.status())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn tracking() -> Tracking {
        let response = json!({
            "playbackTracking": {
                "videostatsPlaybackUrl": {
                    "baseUrl": "https://www.youtube.com/api/stats/playback?ns=yt&docid=4D7u5KF7SP8&len=213.5&ver=1&cpn=old"
                },
                "videostatsWatchtimeUrl": {
                    "baseUrl": "https://www.youtube.com/api/stats/watchtime?ns=yt&docid=4D7u5KF7SP8&len=213.5&ver=1&cpn=old&el=embedded"
                }
            }
        });
        Tracking::from_player_response(&response).unwrap()
    }

    fn params(url: &Url) -> Vec<(String, String)> {
        url.query_pairs().map(|(k, v)| (k.into_owned(), v.into_owned())).collect()
    }

    fn param(url: &Url, name: &str) -> Option<String> {
        url.query_pairs().find(|(key, _)| key == name).map(|(_, value)| value.into_owned())
    }

    #[test]
    fn cpn_is_16_characters_from_youtubes_alphabet_and_varies() {
        let first = new_cpn();
        let second = new_cpn();
        assert_eq!(first.len(), 16);
        assert!(first.bytes().all(|b| CPN_ALPHABET.contains(&b)));
        assert_ne!(first, second);
    }

    #[test]
    fn playback_ping_marks_a_music_play_and_replaces_duplicates() {
        let url = tracking().playback_ping_url("TOKEN");
        assert_eq!(param(&url, "ver").as_deref(), Some("2"));
        assert_eq!(param(&url, "c").as_deref(), Some("WEB_REMIX"));
        assert_eq!(param(&url, "cpn").as_deref(), Some("TOKEN"));
        assert_eq!(param(&url, "el").as_deref(), Some("detailpage"));
        assert_eq!(param(&url, "cmt").as_deref(), Some("212.5"));
        assert_eq!(param(&url, "docid").as_deref(), Some("4D7u5KF7SP8"));
        assert_eq!(params(&url).iter().filter(|(k, _)| k == "ver").count(), 1);
        assert_eq!(params(&url).iter().filter(|(k, _)| k == "cpn").count(), 1);
        assert!(param(&url, "st").is_none());
    }

    #[test]
    fn watchtime_ping_carries_the_watched_range_and_clamps_to_the_track_end() {
        let tracking = tracking();
        let partial = tracking.watchtime_ping_url("TOKEN", 42.0, 42.0);
        assert_eq!(param(&partial, "ver").as_deref(), Some("2"));
        assert_eq!(param(&partial, "c").as_deref(), Some("WEB_REMIX"));
        assert_eq!(param(&partial, "st").as_deref(), Some("0"));
        assert_eq!(param(&partial, "et").as_deref(), Some("42"));
        assert_eq!(param(&partial, "cmt").as_deref(), Some("42"));
        assert_eq!(param(&partial, "rt").as_deref(), Some("42"));
        assert_eq!(param(&partial, "el").as_deref(), Some("detailpage"));
        assert_eq!(params(&partial).iter().filter(|(k, _)| k == "cpn").count(), 1);

        let ended = tracking.watchtime_ping_url("TOKEN", 500.0, 500.0);
        assert_eq!(param(&ended, "et").as_deref(), Some("212.5"));
        assert_eq!(param(&ended, "cmt").as_deref(), Some("212.5"));
    }

    #[test]
    fn watchtime_requires_thirty_seconds_or_a_finished_short_track() {
        let tracking = tracking();
        assert!(!tracking.should_send_watchtime(29.9));
        assert!(tracking.should_send_watchtime(30.0));
        assert!(tracking.should_send_watchtime(212.5));
        let short = Tracking::from_player_response(&json!({
            "playbackTracking": {
                "videostatsPlaybackUrl": { "baseUrl": "https://www.youtube.com/api/stats/playback?len=20" },
                "videostatsWatchtimeUrl": { "baseUrl": "https://www.youtube.com/api/stats/watchtime?len=20" }
            }
        }))
        .unwrap();
        assert!(short.should_send_watchtime(20.0));
        assert!(!short.should_send_watchtime(10.0));
    }

    #[test]
    fn extracts_only_the_remove_from_history_token_of_the_first_matching_entry() {
        let raw = include_str!("../tests/fixtures/history_sanitized.json");
        assert_eq!(remove_feedback_token(raw, "yILr8KdTPsU").as_deref(), Some("sanitized-top-token"));
        assert_eq!(remove_feedback_token(raw, "4D7u5KF7SP8").as_deref(), Some("sanitized-second-token"));
        assert_eq!(remove_feedback_token(raw, "unknown"), None);
        assert_eq!(remove_feedback_token("not json", "yILr8KdTPsU"), None);
    }

    #[test]
    fn cookie_header_keeps_only_youtube_cookies() {
        let raw = "# Netscape HTTP Cookie File\n\
                   .youtube.com\tTRUE\t/\tTRUE\t0\tSID\ta\n\
                   #HttpOnly_.youtube.com\tTRUE\t/\tTRUE\t0\tHSID\tb\n\
                   .google.com\tTRUE\t/\tTRUE\t0\tSID\tc\n\
                   music.youtube.com\tTRUE\t/\tTRUE\t0\tPREF\td\n";
        assert_eq!(netscape_cookie_header(raw).as_deref(), Some("SID=a; HSID=b"));
        assert_eq!(netscape_cookie_header("# Netscape HTTP Cookie File\n"), None);
    }

    #[test]
    fn stats_urls_must_be_https_youtube_hosts() {
        for good in [
            "https://www.youtube.com/api/stats/playback?x=1",
            "https://youtube.com/api/stats/watchtime",
            "https://music.youtube.com/api/stats/playback",
            "https://m.youtube.com/api/stats/playback",
        ] {
            assert!(allowed_stats_url(&Url::parse(good).unwrap()), "{good}");
        }
        for bad in [
            "http://www.youtube.com/api/stats/playback",
            "https://www.youtube.com.evil.com/api/stats/playback",
            "https://youtube.com.evil.com/api/stats/playback",
            "https://evil-youtube.com/api/stats/playback",
            "https://notyoutube.com/api/stats/playback",
            "https://youtube.com@evil.com/api/stats/playback",
            "https://www.youtube.com:8443/api/stats/playback",
            "https://www.googleapis.com/api/stats/playback",
            "https://127.0.0.1/api/stats/playback",
        ] {
            assert!(!allowed_stats_url(&Url::parse(bad).unwrap()), "{bad}");
        }
    }

    #[test]
    fn player_tracking_rejects_untrusted_stats_urls() {
        let trusted = "https://www.youtube.com/api/stats/playback?len=10";
        for bad in [
            "http://www.youtube.com/api/stats/playback?len=10",
            "https://www.youtube.com.evil.com/api/stats/playback?len=10",
            "https://youtube.com.evil.com/api/stats/watchtime?len=10",
        ] {
            let response = json!({
                "playbackTracking": {
                    "videostatsPlaybackUrl": { "baseUrl": trusted },
                    "videostatsWatchtimeUrl": { "baseUrl": bad }
                }
            });
            assert!(Tracking::from_player_response(&response).is_none(), "{bad}");
            let response = json!({
                "playbackTracking": {
                    "videostatsPlaybackUrl": { "baseUrl": bad },
                    "videostatsWatchtimeUrl": { "baseUrl": trusted }
                }
            });
            assert!(Tracking::from_player_response(&response).is_none(), "{bad}");
        }
    }

    #[test]
    fn send_ping_refuses_untrusted_urls_before_any_request() {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let http = reqwest::Client::new();
        for bad in ["https://www.youtube.com.evil.com/api/stats/playback", "http://www.youtube.com/api/stats/playback"]
        {
            let url = Url::parse(bad).unwrap();
            let result = runtime.block_on(send_ping(&http, &url, "SID=secret", "agent"));
            assert!(result.is_err(), "{bad}");
        }
    }
}
