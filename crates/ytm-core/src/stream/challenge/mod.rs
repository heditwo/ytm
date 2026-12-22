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
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use tokio::runtime::Handle;

use crate::{Error, Result};
use engine::Engine;

/// How long to trust the player version before asking YouTube again.
const PLAYER_CHECK_INTERVAL: Duration = Duration::from_secs(30 * 60);
/// Preprocessed players to keep on disk, newest first.
const KEEP_PLAYERS: usize = 3;
/// Longest a caller waits for another caller's preparation before falling back.
const PLAYER_WAIT_TIMEOUT: Duration = Duration::from_secs(30);
/// Longest the iframe API or player script request may take.
const PLAYER_FETCH_TIMEOUT: Duration = Duration::from_secs(20);

/// A YouTube player version, ready to answer challenges.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Player {
    pub(crate) id: String,
    /// The player's signature timestamp, which the player API request must send.
    pub(crate) sts: u32,
}

#[derive(Default)]
struct Current {
    ready: Option<(Player, Instant)>,
    preparing: bool,
}

pub(crate) struct Challenges {
    rt: Handle,
    http: reqwest::Client,
    dir: PathBuf,
    engine: Engine,
    /// The ready player and whether another caller is preparing one. The lock is never held
    /// across network I/O or preprocessing; waiters sleep on the condvar with a deadline.
    current: Mutex<Current>,
    ready: Condvar,
    wait_timeout: Duration,
    fetch_timeout: Duration,
    iframe_api_url: String,
}

impl Challenges {
    pub(crate) fn new(rt: Handle, http: reqwest::Client, dir: PathBuf) -> Self {
        Self {
            rt,
            http,
            dir,
            engine: Engine::start(),
            current: Mutex::default(),
            ready: Condvar::new(),
            wait_timeout: PLAYER_WAIT_TIMEOUT,
            fetch_timeout: PLAYER_FETCH_TIMEOUT,
            iframe_api_url: "https://www.youtube.com/iframe_api".to_owned(),
        }
    }

    /// The current player, loaded and ready. Slow only when YouTube has shipped a new player
    /// since the last run.
    pub(crate) fn player(&self) -> Result<Player> {
        self.player_within(self.wait_timeout)
    }

    fn player_within(&self, wait: Duration) -> Result<Player> {
        let deadline = Instant::now() + wait;
        let mut current = self.current.lock().unwrap_or_else(|err| err.into_inner());
        loop {
            if let Some(player) = fresh_player(&current) {
                return Ok(player);
            }
            if !current.preparing {
                if Instant::now() >= deadline {
                    return Err(challenge_error("timed out waiting for the player"));
                }
                current.preparing = true;
                drop(current);
                let result = self.prepare();
                current = self.current.lock().unwrap_or_else(|err| err.into_inner());
                current.preparing = false;
                if let Ok(player) = &result {
                    current.ready = Some((player.clone(), Instant::now()));
                }
                self.ready.notify_all();
                return result;
            }
            let now = Instant::now();
            if now >= deadline {
                return Err(challenge_error("timed out waiting for the player"));
            }
            let (guard, waited) =
                self.ready.wait_timeout(current, deadline - now).unwrap_or_else(|err| err.into_inner());
            current = guard;
            if waited.timed_out() {
                if let Some(player) = fresh_player(&current) {
                    return Ok(player);
                }
                return Err(challenge_error("timed out waiting for the player"));
            }
        }
    }

    fn prepare(&self) -> Result<Player> {
        let url = self.iframe_api_url.clone();
        let id = self.rt.block_on(async {
            match tokio::time::timeout(self.fetch_timeout, current_player_id(&self.http, &url)).await {
                Ok(result) => result,
                Err(_) => Err(challenge_error("timed out fetching the player version")),
            }
        })?;
        let existing = {
            let current = self.current.lock().unwrap_or_else(|err| err.into_inner());
            current.ready.as_ref().filter(|(player, _)| player.id == id).map(|(player, _)| player.clone())
        };
        match existing {
            Some(player) => Ok(player),
            None => self.load(&id),
        }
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
        let result = self.engine.solve(&player.id, n, sig);
        if result.is_err() {
            let mut current = self.current.lock().unwrap_or_else(|err| err.into_inner());
            if current.ready.as_ref().is_some_and(|(ready, _)| ready.id == player.id) {
                current.ready = None;
            }
        }
        result
    }

    fn load(&self, id: &str) -> Result<Player> {
        std::fs::create_dir_all(&self.dir)?;
        let (code_path, sts_path) = (self.dir.join(format!("{id}.js")), self.dir.join(format!("{id}.sts")));
        let cached = std::fs::read_to_string(&code_path).ok().zip(std::fs::read_to_string(&sts_path).ok());
        let (code, sts) = match cached {
            Some((code, sts)) => (code, sts.trim().parse().map_err(|_| challenge_error("bad cached sts"))?),
            None => {
                let script = self.rt.block_on(async {
                    let fetched = async {
                        let text = self.http.get(player_url(id)).send().await?.error_for_status()?.text().await?;
                        Ok::<String, Error>(text)
                    };
                    match tokio::time::timeout(self.fetch_timeout, fetched).await {
                        Ok(result) => result,
                        Err(_) => Err(challenge_error("timed out fetching the player script")),
                    }
                })?;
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

fn fresh_player(current: &Current) -> Option<Player> {
    current
        .ready
        .as_ref()
        .filter(|(_, checked)| checked.elapsed() < PLAYER_CHECK_INTERVAL)
        .map(|(player, _)| player.clone())
}

fn challenge_error(message: &str) -> Error {
    Error::Challenge(message.to_owned())
}

/// The player version YouTube serves now, from the small iframe API script.
async fn current_player_id(http: &reqwest::Client, url: &str) -> Result<String> {
    let script = http.get(url).send().await?.error_for_status()?.text().await?;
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
    use std::io::Read;
    use std::net::TcpListener;
    use std::sync::Arc;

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

    #[test]
    fn a_waiting_caller_times_out_while_the_fetch_is_stuck() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        std::thread::spawn(move || {
            for socket in listener.incoming().flatten() {
                std::thread::spawn(move || {
                    let mut socket = socket;
                    let mut buf = [0u8; 1024];
                    let _ = socket.read(&mut buf);
                    std::thread::sleep(Duration::from_secs(3));
                });
            }
        });
        let rt = tokio::runtime::Builder::new_multi_thread().worker_threads(1).enable_all().build().unwrap();
        let dir = std::env::temp_dir().join(format!("ytm-challenge-test-{}", std::process::id()));
        let challenges = Arc::new(Challenges {
            rt: rt.handle().clone(),
            http: crate::client::http_client(),
            dir,
            engine: Engine::start(),
            current: Mutex::default(),
            ready: Condvar::new(),
            wait_timeout: Duration::from_millis(150),
            fetch_timeout: Duration::from_millis(700),
            iframe_api_url: format!("http://{addr}/iframe_api"),
        });

        let leader = Arc::clone(&challenges);
        let started = Instant::now();
        let leader = std::thread::spawn(move || {
            let result = leader.player();
            (result, started.elapsed())
        });
        std::thread::sleep(Duration::from_millis(50));
        let started = Instant::now();
        let err = challenges.player().unwrap_err();
        let waited = started.elapsed();
        assert!(err.to_string().contains("timed out"), "{err}");
        assert!(waited < Duration::from_millis(450), "waited {waited:?} while the fetch was still stuck");

        let (leader_result, took) = leader.join().unwrap();
        assert!(leader_result.is_err());
        assert!(took >= Duration::from_millis(600), "leader finished too early: {took:?}");
    }
}
