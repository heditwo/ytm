//! Runs yt-dlp's solver over a player script in an external JavaScript runtime.

use std::path::Path;
use std::time::Instant;

use serde_json::json;

use super::runtimes::{self, Runtime};
use crate::{Error, Result, process};

const LIB: &str = include_str!("../../../vendor/ejs/yt.solver.lib.min.js");
const CORE: &str = include_str!("../../../vendor/ejs/yt.solver.core.min.js");
/// What yt-dlp puts between the two scripts: `require` for the bundled parser and printer, and
/// `structuredClone` for runtimes without it.
const GLUE: &str = r#"
function require(name) { const found = (lib?.lib ?? lib)[name]; if (!found) { throw "Missing library: " + name; } return found; }
if (typeof structuredClone !== "function") { var structuredClone = (x) => JSON.parse(JSON.stringify(x)); }
"#;

/// The player cut down to its challenge functions, as code for the engine.
pub(super) fn preprocess(player: &str, scratch: &Path) -> Result<String> {
    let chain = runtimes::chain(scratch);
    if chain.is_empty() {
        return Err(Error::Challenge(
            "needs a JavaScript runtime to read YouTube's player: install Node.js, Deno, Bun or QuickJS".into(),
        ));
    }
    let input = json!({ "type": "player", "player": player, "requests": [], "output_preprocessed": true });
    let script = format!(
        "{LIB}\n{GLUE}\n{CORE}\nvar INPUT = {input};\nconsole.log(JSON.stringify(jsc.default(INPUT).preprocessed_player));\n"
    );
    // QuickJS cannot run a script from stdin, so all runtimes get a file.
    let path = scratch.join(format!("preprocess-{}.js", std::process::id()));
    std::fs::write(&path, script)?;
    let result = try_runtimes(&chain, &path, scratch);
    std::fs::remove_file(&path).ok();
    result
}

fn try_runtimes(chain: &[Runtime], script: &Path, scratch: &Path) -> Result<String> {
    let mut last_error = None;
    for runtime in chain {
        let started = Instant::now();
        match run(runtime, script) {
            Ok(code) => {
                runtimes::record(scratch, runtime, started.elapsed());
                return Ok(code);
            }
            Err(err) => {
                eprintln!("ytm: {} runtime failed: {err}", runtime.name());
                last_error = Some(format!("{}: {err}", runtime.name()));
            }
        }
    }
    let detail = last_error.unwrap_or_else(|| "no runtime available".into());
    Err(Error::Challenge(format!("no JavaScript runtime could read YouTube's player ({detail})")))
}

fn run(runtime: &Runtime, script: &Path) -> std::result::Result<String, String> {
    let mut command = process::helper_at(&runtime.path);
    command.args(runtime.args()).arg(script);
    let output = process::output_with_timeout(&mut command, runtime.timeout()).map_err(|err| err.to_string())?;
    if !output.status.success() {
        let code = output.status.code().map_or_else(|| "a signal".into(), |code| code.to_string());
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stderr = stderr.trim();
        return Err(if stderr.is_empty() {
            format!("exited with {code}")
        } else {
            format!("exited with {code}: {stderr}")
        });
    }
    serde_json::from_slice(&output.stdout).map_err(|err| format!("bad output: {err}"))
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};

    use super::*;
    use crate::stream::challenge::runtimes::Kind;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ytm-preprocess-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn script(dir: &Path, name: &str, body: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn runtime(kind: Kind, path: PathBuf) -> Runtime {
        Runtime::new(kind, path, "test".into())
    }

    #[test]
    fn falls_back_after_failures() {
        let dir = scratch("fallback");
        let broken = runtime(Kind::Node, script(&dir, "broken-node", "echo boom >&2; exit 3"));
        let garbage = runtime(Kind::Deno, script(&dir, "bad-den", "echo not-json"));
        let working = runtime(Kind::QuickJsNg, script(&dir, "good-qjs", r#"printf '"ok"'"#));
        let player = dir.join("player.js");
        std::fs::write(&player, "").unwrap();
        let code = try_runtimes(&[broken, garbage, working], &player, &dir).unwrap();
        assert_eq!(code, "ok");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn reports_when_all_runtimes_fail() {
        let dir = scratch("all-fail");
        let broken = runtime(Kind::Node, script(&dir, "broken", "exit 1"));
        let player = dir.join("player.js");
        std::fs::write(&player, "").unwrap();
        let err = try_runtimes(&[broken], &player, &dir).unwrap_err();
        assert!(err.to_string().contains("node"), "{err}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
