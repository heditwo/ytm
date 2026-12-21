//! JavaScript runtimes for preprocessing the player, ordered by measured speed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use crate::process;

const STATS_FILE: &str = "runtime-timings.json";
const PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const SCRIPT_TIMEOUT: Duration = Duration::from_secs(30);
const QUICKJS_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Node,
    Deno,
    Bun,
    QuickJsNg,
    QuickJs,
}

impl Kind {
    fn program(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Deno => "deno",
            Self::Bun => "bun",
            Self::QuickJsNg | Self::QuickJs => "qjs",
        }
    }

    fn ytdlp_name(self) -> &'static str {
        match self {
            Self::Node => "node",
            Self::Deno => "deno",
            Self::Bun => "bun",
            Self::QuickJsNg | Self::QuickJs => "quickjs",
        }
    }

    fn default_rank(self) -> usize {
        match self {
            Self::Node => 0,
            Self::Deno => 1,
            Self::Bun => 2,
            Self::QuickJsNg | Self::QuickJs => 3,
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Runtime {
    pub(super) kind: Kind,
    pub(super) path: PathBuf,
    version: String,
}

impl Runtime {
    pub(super) fn new(kind: Kind, path: PathBuf, version: String) -> Self {
        Self { kind, path, version }
    }

    pub(super) fn name(&self) -> &'static str {
        self.kind.ytdlp_name()
    }

    pub(super) fn args(&self) -> &'static [&'static str] {
        match self.kind {
            Kind::Node => &[],
            Kind::Deno => &["run", "--no-config", "--no-prompt", "--no-code-cache"],
            Kind::Bun => &["--bun", "run", "--no-addons", "--no-install"],
            Kind::QuickJsNg | Kind::QuickJs => &["--script"],
        }
    }

    pub(super) fn timeout(&self) -> Duration {
        match self.kind {
            Kind::QuickJsNg | Kind::QuickJs => QUICKJS_TIMEOUT,
            _ => SCRIPT_TIMEOUT,
        }
    }

    pub(super) fn ytdlp_spec(&self) -> String {
        format!("{}:{}", self.kind.ytdlp_name(), self.path.display())
    }

    fn key(&self) -> String {
        format!("{}\t{}\t{}", self.kind.program(), self.path.display(), self.version)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Version(Vec<i64>);

impl Version {
    fn parse(raw: &str) -> Self {
        Self(raw.split(['-', '.']).map(|part| part.parse().unwrap_or(-1)).collect())
    }
}

fn at_least(version: &Version, min: [i64; 3]) -> bool {
    version.0.as_slice() >= min.as_slice()
}

fn at_most(version: &Version, max: [i64; 3]) -> bool {
    version.0.as_slice() <= max.as_slice()
}

fn supported(kind: Kind, version: &Version) -> bool {
    match kind {
        Kind::Node => at_least(version, [22, 0, 0]),
        Kind::Deno => at_least(version, [2, 3, 0]),
        Kind::Bun => at_least(version, [1, 2, 11]) && at_most(version, [1, 3, 14]),
        // Older builds are correct but take minutes on the 3 MB player script.
        Kind::QuickJsNg => at_least(version, [0, 12, 0]),
        Kind::QuickJs => at_least(version, [2025, 4, 26]),
    }
}

fn parse_version(kind: Kind, stdout: &str, stderr: &str) -> Option<(Kind, String, Version)> {
    let (kind, raw) = match kind {
        Kind::Node => {
            let line = stdout.lines().map(str::trim).find(|line| !line.is_empty())?;
            let raw = line.strip_prefix('v')?.split_whitespace().next()?.to_owned();
            (Kind::Node, raw)
        }
        Kind::Deno => {
            let rest = stdout.lines().find_map(|line| line.trim().strip_prefix("deno "))?;
            let raw = rest.split_whitespace().next()?.to_owned();
            (Kind::Deno, raw)
        }
        Kind::Bun => {
            let raw = stdout.split_whitespace().next()?.to_owned();
            (Kind::Bun, raw)
        }
        Kind::QuickJsNg | Kind::QuickJs => {
            let output = format!("{stdout}\n{stderr}");
            let is_ng = output.contains("QuickJS-ng");
            let raw = output.lines().find_map(quickjs_version)?.to_owned();
            (if is_ng { Kind::QuickJsNg } else { Kind::QuickJs }, raw)
        }
    };
    let version = Version::parse(&raw);
    Some((kind, raw, version))
}

fn quickjs_version(line: &str) -> Option<&str> {
    let line = line.trim();
    let rest = line.strip_prefix("QuickJS-ng").or_else(|| line.strip_prefix("QuickJS"))?;
    let rest = rest.trim_start().strip_prefix("version")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    rest.split_whitespace().next()
}

fn probe(kind: Kind, path: PathBuf) -> Option<Runtime> {
    let mut command = process::helper_at(&path);
    let quickjs = matches!(kind, Kind::QuickJsNg | Kind::QuickJs);
    command.arg(if quickjs { "--help" } else { "--version" });
    let output = process::output_with_timeout(&mut command, PROBE_TIMEOUT).ok()?;
    // QuickJS has no --version and prints --help with exit status 1.
    if !quickjs && !output.status.success() {
        return None;
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    let (kind, version, tuple) = parse_version(kind, &stdout, &stderr)?;
    supported(kind, &tuple).then(|| Runtime::new(kind, path, version))
}

fn discover() -> Vec<Runtime> {
    [Kind::Node, Kind::Deno, Kind::Bun, Kind::QuickJsNg]
        .into_iter()
        .filter_map(|kind| candidates(kind.program()).into_iter().find_map(|path| probe(kind, path)))
        .collect()
}

fn candidates(program: &str) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(path) = process::bundled(program) {
        paths.push(path);
    }
    if let Some(path) = process::on_path(program)
        && !paths.contains(&path)
    {
        paths.push(path);
    }
    paths
}

static AVAILABLE: OnceLock<Vec<Runtime>> = OnceLock::new();

fn available() -> &'static [Runtime] {
    AVAILABLE.get_or_init(discover)
}

type Times = BTreeMap<String, u64>;

/// The available runtimes, fastest known first. Unmeasured runtimes follow in the default
/// order.
pub(super) fn chain(cache_dir: &Path) -> Vec<Runtime> {
    ordered(available().to_vec(), &load_stats(cache_dir))
}

fn ordered(mut runtimes: Vec<Runtime>, stats: &Times) -> Vec<Runtime> {
    runtimes.sort_by_key(|runtime| match stats.get(&runtime.key()) {
        Some(&millis) => (0, millis, runtime.kind.default_rank()),
        None => (1, 0, runtime.kind.default_rank()),
    });
    runtimes
}

fn stats_path(cache_dir: &Path) -> PathBuf {
    cache_dir.join(STATS_FILE)
}

fn load_stats(cache_dir: &Path) -> Times {
    if cache_dir.as_os_str().is_empty() {
        return Times::new();
    }
    std::fs::read(stats_path(cache_dir)).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
}

pub(super) fn record(cache_dir: &Path, runtime: &Runtime, elapsed: Duration) {
    if cache_dir.as_os_str().is_empty() {
        return;
    }
    let mut stats = load_stats(cache_dir);
    let millis = u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX);
    stats.insert(runtime.key(), millis);
    let Ok(contents) = serde_json::to_vec_pretty(&stats) else { return };
    let _ = std::fs::create_dir_all(cache_dir);
    let _ = std::fs::write(stats_path(cache_dir), contents);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_runtime_versions() {
        let deno = "deno 2.6.4 (stable, release, x86_64-unknown-linux-gnu)\nv8 13.6.233.10-rusty\ntypescript 5.8.3";
        let (kind, raw, version) = parse_version(Kind::Deno, deno, "").unwrap();
        assert_eq!((kind, raw.as_str()), (Kind::Deno, "2.6.4"));
        assert!(supported(kind, &version));

        let (kind, raw, _) = parse_version(Kind::Node, "v24.11.1\n", "").unwrap();
        assert_eq!((kind, raw.as_str()), (Kind::Node, "24.11.1"));

        let (kind, raw, _) = parse_version(Kind::Bun, "1.2.20\n", "").unwrap();
        assert_eq!((kind, raw.as_str()), (Kind::Bun, "1.2.20"));

        let ng = "QuickJS-ng version 0.18.0\nusage: qjs [options] [file [args]]";
        let (kind, raw, version) = parse_version(Kind::QuickJsNg, ng, "").unwrap();
        assert_eq!((kind, raw.as_str()), (Kind::QuickJsNg, "0.18.0"));
        assert!(supported(kind, &version));

        let bellard = "QuickJS version 2026-06-04\nusage: qjs [options] [file [args]]";
        let (kind, raw, version) = parse_version(Kind::QuickJsNg, "", bellard).unwrap();
        assert_eq!((kind, raw.as_str()), (Kind::QuickJs, "2026-06-04"));
        assert!(supported(kind, &version));

        assert!(parse_version(Kind::Node, "", "").is_none());
        assert!(parse_version(Kind::Deno, "deno\n", "").is_none());
        assert!(parse_version(Kind::QuickJsNg, "usage: qjs\n", "").is_none());
    }

    #[test]
    fn rejects_unsupported_versions() {
        let check = |kind: Kind, raw: &str| supported(kind, &Version::parse(raw));
        assert!(check(Kind::Deno, "2.3.0"));
        assert!(!check(Kind::Deno, "2.2.9"));
        assert!(check(Kind::Node, "22.0.0"));
        assert!(!check(Kind::Node, "21.9.0"));
        assert!(check(Kind::Bun, "1.2.11"));
        assert!(!check(Kind::Bun, "1.2.10"));
        assert!(check(Kind::Bun, "1.3.14"));
        assert!(!check(Kind::Bun, "1.3.15"));
        assert!(check(Kind::QuickJsNg, "0.12.0"));
        assert!(!check(Kind::QuickJsNg, "0.11.0"));
        assert!(check(Kind::QuickJs, "2025-04-26"));
        assert!(!check(Kind::QuickJs, "2025-04-25"));
    }

    fn runtime(kind: Kind, program: &str) -> Runtime {
        Runtime::new(kind, PathBuf::from(format!("/bin/{program}")), "1.0.0".into())
    }

    fn names(runtimes: &[Runtime]) -> Vec<&'static str> {
        runtimes.iter().map(Runtime::name).collect()
    }

    #[test]
    fn orders_by_measured_time_then_default_order() {
        let node = runtime(Kind::Node, "node");
        let deno = runtime(Kind::Deno, "deno");
        let bun = runtime(Kind::Bun, "bun");
        let qjs = runtime(Kind::QuickJsNg, "qjs");
        let mut stats = Times::new();
        stats.insert(deno.key(), 700);
        stats.insert(node.key(), 800);
        stats.insert(qjs.key(), 4500);
        let sorted = ordered(vec![node.clone(), deno.clone(), bun.clone(), qjs.clone()], &stats);
        assert_eq!(names(&sorted), ["deno", "node", "quickjs", "bun"]);

        let mut only_node = Times::new();
        only_node.insert(node.key(), 900);
        let sorted = ordered(vec![deno, bun, qjs, node], &only_node);
        assert_eq!(names(&sorted), ["node", "deno", "bun", "quickjs"]);
    }

    #[test]
    fn stats_round_trip_and_ignore_corrupt_file() {
        let dir = std::env::temp_dir().join(format!("ytm-runtimes-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        assert!(load_stats(&dir).is_empty());
        let node = runtime(Kind::Node, "node");
        record(&dir, &node, Duration::from_millis(690));
        let stats = load_stats(&dir);
        assert_eq!(stats.get(&node.key()), Some(&690));
        let reread: Times = serde_json::from_slice(&std::fs::read(stats_path(&dir)).unwrap()).unwrap();
        assert_eq!(reread.get(&node.key()), Some(&690));

        std::fs::write(stats_path(&dir), "{not json").unwrap();
        assert!(load_stats(&dir).is_empty());
        std::fs::write(stats_path(&dir), "[1, 2]").unwrap();
        assert!(load_stats(&dir).is_empty());

        record(&dir, &node, Duration::from_millis(120));
        assert_eq!(load_stats(&dir).get(&node.key()), Some(&120));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
