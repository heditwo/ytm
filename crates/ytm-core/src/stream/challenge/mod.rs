//! YouTube's JavaScript challenges.
//!
//! Stream URLs carry two challenges that only YouTube's player script can answer: `n`, which
//! YouTube throttles to a crawl when wrong, and `sig`, without which some URLs are refused. The
//! functions that answer them are hidden in a 3 MB player script that changes every week or two.
//!
//! ytm uses yt-dlp's solver scripts (yt-dlp/ejs, vendored in `vendor/ejs`) in two steps:
//!
//! 1. Once per player version, [`preprocess`] parses the player and cuts out the two functions.
//!    That takes a JavaScript parser running in JavaScript, so it runs in the fastest runtime
//!    available (Deno or Node 0.7 s, QuickJS 4.5 s) and the result is kept on disk.
//! 2. The [`engine`] keeps those functions loaded in an embedded QuickJS, where each answer
//!    takes under a millisecond.
//!
//! yt-dlp itself repeats step 1 for every track, which is where its seconds per track go.

mod engine;
mod preprocess;
mod runtimes;

use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tokio::runtime::Handle;

use crate::{Error, Result};
use engine::Engine;

/// How long to trust the player version before asking YouTube again.
const PLAYER_CHECK_INTERVAL: Duration = Duration::from_secs(30 * 60);
/// Preprocessed players to keep on disk, newest first.
const KEEP_PLAYERS: usize = 3;

/// A YouTube player version, ready to answer challenges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Player {
    pub(crate) id: String,
    /// The player's signature timestamp, which the player API request must send.
    pub(crate) sts: u32,
}

pub(crate) struct Challenges {
    rt: Handle,
    http: reqwest::Client,
    dir: PathBuf,
    engine: Engine,
    /// The current player and when it was last confirmed. The mutex also serialises
    /// preparation, so concurrent requests wait for one preprocessing run.
    current: Mutex<Option<(Player, Instant)>>,
}

impl Challenges {
    pub(crate) fn new(rt: Handle, http: reqwest::Client, dir: PathBuf) -> Self {
        Self { rt, http, dir, engine: Engine::start(), current: Mutex::default() }
    }

    /// The current player, loaded and ready. Slow only when YouTube has shipped a new player
    /// since the last run.
    pub(crate) fn player(&self) -> Result<Player> {
        let mut current = self.current.lock().unwrap();
        if let Some((player, checked)) = current.as_ref()
            && checked.elapsed() < PLAYER_CHECK_INTERVAL
        {
            return Ok(player.clone());
        }
        let id = self.rt.block_on(current_player_id(&self.http))?;
        let player = match current.as_ref() {
            Some((player, _)) if player.id == id => player.clone(),
            _ => self.load(&id)?,
        };
        *current = Some((player.clone(), Instant::now()));
        Ok(player)
    }

    /// The JavaScript runtimes for yt-dlp's `--js-runtimes`, fastest first, as this machine
    /// measured them.
    pub(crate) fn ytdlp_js_runtimes(&self) -> Vec<String> {
        runtimes::chain(&self.dir).iter().map(runtimes::Runtime::ytdlp_spec).collect()
    }

    /// Answers the challenges, in order.
    pub(crate) fn solve(
        &self,
        player: &Player,
        n: Vec<String>,
        sig: Vec<String>,
    ) -> Result<(Vec<String>, Vec<String>)> {
        self.engine.solve(&player.id, n, sig)
    }

    fn load(&self, id: &str) -> Result<Player> {
        std::fs::create_dir_all(&self.dir)?;
        let (code_path, sts_path) = (self.dir.join(format!("{id}.js")), self.dir.join(format!("{id}.sts")));
        let cached = std::fs::read_to_string(&code_path).ok().zip(std::fs::read_to_string(&sts_path).ok());
        let (code, sts) = match cached {
            Some((code, sts)) => (code, sts.trim().parse().map_err(|_| challenge_error("bad cached sts"))?),
            None => {
                let script = self
                    .rt
                    .block_on(async { self.http.get(player_url(id)).send().await?.error_for_status()?.text().await })?;
                let sts = signature_timestamp(&script).ok_or_else(|| challenge_error("no signature timestamp"))?;
                let code = preprocess::preprocess(&script, &self.dir)?;
                std::fs::write(&code_path, &code)?;
                std::fs::write(&sts_path, sts.to_string())?;
                self.prune();
                (code, sts)
            }
        };
        self.engine.load(id, code)?;
        Ok(Player { id: id.to_owned(), sts })
    }

    fn prune(&self) {
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return };
        let mut players: Vec<_> = entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "js"))
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        players.sort_by_key(|(modified, _)| std::cmp::Reverse(*modified));
        for (_, path) in players.into_iter().skip(KEEP_PLAYERS) {
            std::fs::remove_file(path.with_extension("sts")).ok();
            std::fs::remove_file(path).ok();
        }
    }
}

fn challenge_error(message: &str) -> Error {
    Error::Challenge(message.to_owned())
}

/// The player version YouTube serves now, from the small iframe API script.
async fn current_player_id(http: &reqwest::Client) -> Result<String> {
    let script = http.get("https://www.youtube.com/iframe_api").send().await?.error_for_status()?.text().await?;
    parse_player_id(&script).ok_or_else(|| challenge_error("no player version in iframe_api"))
}

fn parse_player_id(iframe_api: &str) -> Option<String> {
    const MARKER: &str = r"\/s\/player\/";
    let start = iframe_api.find(MARKER)? + MARKER.len();
    let id: String = iframe_api[start..].chars().take_while(char::is_ascii_alphanumeric).collect();
    (id.len() == 8).then_some(id)
}

fn player_url(id: &str) -> String {
    format!("https://www.youtube.com/s/player/{id}/player_ias.vflset/en_US/base.js")
}

fn signature_timestamp(player: &str) -> Option<u32> {
    let start = ["signatureTimestamp:", "signatureTimestamp="]
        .iter()
        .find_map(|marker| player.find(marker).map(|i| i + marker.len()))?;
    player[start..].chars().take_while(char::is_ascii_digit).collect::<String>().parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_player_version() {
        let api = r#"var scriptUrl = 'https:\/\/www.youtube.com\/s\/player\/e03ac44d\/www-widgetapi.vflset\/www-widgetapi.js';"#;
        assert_eq!(parse_player_id(api).as_deref(), Some("e03ac44d"));
        assert_eq!(parse_player_id("nothing here"), None);
    }

    #[test]
    fn finds_the_signature_timestamp() {
        assert_eq!(signature_timestamp("a={signatureTimestamp:20437,b:1}"), Some(20437));
        assert_eq!(signature_timestamp("c.signatureTimestamp=20437;"), Some(20437));
        assert_eq!(signature_timestamp("none"), None);
    }
}
