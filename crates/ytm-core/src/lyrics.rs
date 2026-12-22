//! Song lyrics from YouTube Music: time-synced when the Android Music endpoint offers them,
//! plain text otherwise, cached per track on disk.

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use rustypipe::client::{ClientType, RustyPipe, RustyPipeQuery};
use serde_json::{Value, json};
use tokio::runtime::Handle;

use crate::{Error, Result, paths};

const TIMED_URL: &str = "https://music.youtube.com/youtubei/v1/browse?alt=json&prettyPrint=false";
const ANDROID_MUSIC_VERSION: &str = "7.21.50";
const TIMED_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LyricLine {
    /// Milliseconds from the start of the track. Zero for plain lyrics.
    pub start_ms: u32,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lyrics {
    pub lines: Vec<LyricLine>,
    /// True when `lines` carry timestamps from YouTube Music's timed lyrics model.
    pub synced: bool,
    /// Lyrics source, such as "Source: Musixmatch".
    pub source: String,
}

impl Lyrics {
    pub fn plain(body: &str, footer: &str) -> Self {
        let lines = body.lines().map(|line| LyricLine { start_ms: 0, text: line.trim_end().to_owned() }).collect();
        Self { lines, synced: false, source: footer.trim().to_owned() }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|line| line.text.trim().is_empty())
    }

    /// The line that contains `position_ms`, or `None` before the first line.
    pub fn current_line(&self, position_ms: u32) -> Option<usize> {
        if !self.synced {
            return None;
        }
        current_line(&self.lines, position_ms)
    }
}

/// Index of the last synced line that started at or before `position_ms`.
pub fn current_line(lines: &[LyricLine], position_ms: u32) -> Option<usize> {
    let next = lines.partition_point(|line| line.start_ms <= position_ms);
    next.checked_sub(1)
}

/// Fetches lyrics and caches them as one small JSON file per track.
pub struct LyricsService {
    rt: Handle,
    rp: RustyPipe,
    http: reqwest::Client,
    cache_dir: PathBuf,
}

impl LyricsService {
    pub(crate) fn new(rt: Handle, rp: RustyPipe, http: reqwest::Client, cache_dir: PathBuf) -> Self {
        Self { rt, rp, http, cache_dir }
    }

    /// Returns lyrics from the disk cache when present, timestamped with the cache entry.
    pub fn cached(&self, video_id: &str) -> Option<Option<Lyrics>> {
        let raw = fs::read_to_string(self.cache_file(video_id)).ok()?;
        let value: Value = serde_json::from_str(&raw).ok()?;
        lyrics_from_cached(&value)
    }

    /// Fetches lyrics for a track, reading or writing the disk cache.
    pub fn get(&self, video_id: &str) -> Result<Option<Lyrics>> {
        if let Some(cached) = self.cached(video_id) {
            return Ok(cached);
        }
        let lyrics = self.fetch(video_id)?;
        self.write_cache(video_id, lyrics.as_ref());
        Ok(lyrics)
    }

    fn fetch(&self, video_id: &str) -> Result<Option<Lyrics>> {
        let query = self.query();
        let details = self.rt.block_on(query.music_details(video_id))?;
        let Some(lyrics_id) = details.lyrics_id else {
            return Ok(None);
        };
        if let Ok(Some(lyrics)) = self.rt.block_on(self.timed_lyrics(&lyrics_id)) {
            return Ok(Some(lyrics));
        }
        let plain = self.rt.block_on(self.query().music_lyrics(&lyrics_id))?;
        let lyrics = Lyrics::plain(&plain.body, &plain.footer);
        Ok((!lyrics.is_empty()).then_some(lyrics))
    }

    async fn timed_lyrics(&self, lyrics_id: &str) -> Result<Option<Lyrics>> {
        let body = json!({
            "context": {
                "client": {
                    "clientName": "ANDROID_MUSIC",
                    "clientVersion": ANDROID_MUSIC_VERSION,
                    "androidSdkVersion": 33,
                    "osName": "Android",
                    "osVersion": "13",
                    "platform": "MOBILE",
                    "clientFormFactor": "SMALL_FORM_FACTOR",
                    "hl": "en",
                    "gl": "US",
                }
            },
            "browseId": lyrics_id,
        });
        let raw = tokio::time::timeout(TIMED_TIMEOUT, async {
            let response = self
                .http
                .post(TIMED_URL)
                .header(
                    "User-Agent",
                    format!(
                        "com.google.android.apps.youtube.music/{ANDROID_MUSIC_VERSION} (Linux; U; Android 13) gzip"
                    ),
                )
                .json(&body)
                .send()
                .await?;
            response.text().await
        })
        .await
        .map_err(|_| Error::Io(std::io::Error::new(std::io::ErrorKind::TimedOut, "timed lyrics request")))??;
        let value: Value = serde_json::from_str(&raw)
            .map_err(|err| Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err)))?;
        Ok(parse_timed_response(&value))
    }

    fn query(&self) -> RustyPipeQuery {
        let query = self.rp.query();
        if query.auth_enabled(ClientType::DesktopMusic) { query.authenticated() } else { query }
    }

    fn cache_file(&self, video_id: &str) -> PathBuf {
        let safe: String = video_id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
        self.cache_dir.join(format!("{safe}.json"))
    }

    fn write_cache(&self, video_id: &str, lyrics: Option<&Lyrics>) {
        let result = (|| -> Result<()> {
            paths::ensure_private_dir(&self.cache_dir)?;
            let raw = serde_json::to_string(&cached_to_value(lyrics))
                .map_err(|err| Error::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, err)))?;
            paths::write_private(&self.cache_file(video_id), &raw)
        })();
        if let Err(err) = result {
            eprintln!("ytm: could not cache lyrics: {err}");
        }
    }
}

/// The timed lyrics model in a browse response for the Android Music client.
fn parse_timed_response(response: &Value) -> Option<Lyrics> {
    let data = response
        .pointer("/contents/elementRenderer/newElement/type/componentType/model/timedLyricsModel/lyricsData")?;
    let lines = data.get("timedLyricsData")?.as_array()?;
    let mut parsed = Vec::new();
    for line in lines {
        let Some(text) = line.get("lyricLine").and_then(Value::as_str) else { continue };
        let start_ms = line.pointer("/cueRange/startTimeMilliseconds").and_then(milliseconds).unwrap_or(0);
        parsed.push(LyricLine { start_ms, text: text.trim_end().to_owned() });
    }
    if parsed.iter().all(|line| line.text.trim().is_empty()) {
        return None;
    }
    parsed.sort_by_key(|line| line.start_ms);
    let source = data.get("sourceMessage").and_then(Value::as_str).unwrap_or_default().trim().to_owned();
    Some(Lyrics { lines: parsed, synced: true, source })
}

fn milliseconds(value: &Value) -> Option<u32> {
    if let Some(number) = value.as_u64() {
        return Some(number.min(u64::from(u32::MAX)) as u32);
    }
    value.as_str()?.parse::<f64>().ok().map(|ms| ms.max(0.0).min(f64::from(u32::MAX)) as u32)
}

/// The plain description shelf in a browse response for the web Music client.
#[cfg(test)]
fn parse_plain_response(response: &Value) -> Option<Lyrics> {
    let shelf = response
        .pointer("/contents/sectionListRenderer/contents")
        .and_then(Value::as_array)?
        .iter()
        .find_map(|entry| entry.get("musicDescriptionShelfRenderer"))?;
    let body = text_runs(shelf.get("description")?)?;
    let footer = shelf.get("footer").and_then(text_runs).unwrap_or_default();
    let lyrics = Lyrics::plain(&body, &footer);
    (!lyrics.is_empty()).then_some(lyrics)
}

#[cfg(test)]
fn text_runs(value: &Value) -> Option<String> {
    let runs = value.get("runs")?.as_array()?;
    Some(runs.iter().filter_map(|run| run.get("text").and_then(Value::as_str)).collect())
}

fn cached_to_value(lyrics: Option<&Lyrics>) -> Value {
    let lyrics = match lyrics {
        Some(lyrics) => json!({
            "synced": lyrics.synced,
            "source": lyrics.source,
            "lines": lyrics.lines.iter().map(|line| json!({ "start_ms": line.start_ms, "text": line.text })).collect::<Vec<_>>(),
        }),
        None => Value::Null,
    };
    json!({ "version": 1, "lyrics": lyrics })
}

fn lyrics_from_cached(value: &Value) -> Option<Option<Lyrics>> {
    if value.get("version")?.as_u64()? != 1 {
        return None;
    }
    let lyrics = value.get("lyrics")?;
    if lyrics.is_null() {
        return Some(None);
    }
    let lines = lyrics
        .get("lines")?
        .as_array()?
        .iter()
        .map(|line| {
            Some(LyricLine {
                start_ms: line.get("start_ms")?.as_u64()? as u32,
                text: line.get("text")?.as_str()?.to_owned(),
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(Some(Lyrics {
        lines,
        synced: lyrics.get("synced")?.as_bool()?,
        source: lyrics.get("source").and_then(Value::as_str).unwrap_or_default().to_owned(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> Value {
        let raw = match name {
            "lyrics_plain.json" => include_str!("../tests/fixtures/lyrics_plain.json"),
            "lyrics_timed.json" => include_str!("../tests/fixtures/lyrics_timed.json"),
            _ => panic!("unknown fixture {name}"),
        };
        serde_json::from_str(raw).unwrap()
    }

    #[test]
    fn parses_plain_lyrics_fixture() {
        let lyrics = parse_plain_response(&fixture("lyrics_plain.json")).unwrap();
        assert!(!lyrics.synced);
        assert_eq!(lyrics.source, "Source: Musixmatch");
        assert_eq!(lyrics.lines[0].text, "Like the legend of the phoenix");
        assert!(lyrics.lines.iter().any(|line| line.text.is_empty()), "keeps stanza breaks");
        assert!(lyrics.lines.iter().any(|line| line.text == "We're up all night to get lucky"));
        assert_eq!(lyrics.current_line(10_000), None);
    }

    #[test]
    fn parses_timed_lyrics_fixture() {
        let lyrics = parse_timed_response(&fixture("lyrics_timed.json")).unwrap();
        assert!(lyrics.synced);
        assert_eq!(lyrics.source, "Source: Musixmatch");
        assert_eq!(lyrics.lines.len(), 24);
        assert_eq!(lyrics.lines[0], LyricLine { start_ms: 0, text: "♪".into() });
        assert_eq!(lyrics.lines[1], LyricLine { start_ms: 31_650, text: "Like the legend of the phoenix".into() });
        assert_eq!(lyrics.lines[2], LyricLine { start_ms: 35_840, text: "All ends with beginnings".into() });
    }

    #[test]
    fn finds_current_line() {
        let lyrics = parse_timed_response(&fixture("lyrics_timed.json")).unwrap();
        assert_eq!(lyrics.current_line(0), Some(0));
        assert_eq!(lyrics.current_line(31_649), Some(0));
        assert_eq!(lyrics.current_line(31_650), Some(1));
        assert_eq!(lyrics.current_line(35_839), Some(1));
        assert_eq!(lyrics.current_line(35_840), Some(2));
        assert_eq!(lyrics.current_line(10_000_000), Some(23));

        let shifted =
            vec![LyricLine { start_ms: 1_000, text: "one".into() }, LyricLine { start_ms: 2_000, text: "two".into() }];
        assert_eq!(current_line(&shifted, 0), None);
        assert_eq!(current_line(&shifted, 999), None);
        assert_eq!(current_line(&shifted, 1_000), Some(0));
        assert_eq!(current_line(&[], 5_000), None);
    }

    #[test]
    fn caches_plain_and_synced_lyrics_as_json() {
        let timed = parse_timed_response(&fixture("lyrics_timed.json"));
        let encoded = cached_to_value(timed.as_ref());
        assert_eq!(lyrics_from_cached(&encoded), Some(timed));

        let plain = parse_plain_response(&fixture("lyrics_plain.json"));
        let encoded = cached_to_value(plain.as_ref());
        assert_eq!(lyrics_from_cached(&encoded), Some(plain));

        let encoded = cached_to_value(None);
        assert_eq!(lyrics_from_cached(&encoded), Some(None));
        assert_eq!(lyrics_from_cached(&json!({ "version": 2, "lyrics": null })), None);
    }

    #[test]
    fn plain_lyrics_from_rustypipe_split_into_lines() {
        let lyrics = Lyrics::plain("First line\r\n\nSecond line\n", "Source: LyricFind");
        assert!(!lyrics.synced);
        assert_eq!(lyrics.source, "Source: LyricFind");
        assert_eq!(
            lyrics.lines.iter().map(|line| line.text.as_str()).collect::<Vec<_>>(),
            ["First line", "", "Second line"]
        );
    }
}
