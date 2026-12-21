//! Runs yt-dlp's solver over a player script in an external JavaScript runtime.

use std::path::{Path, PathBuf};

use serde_json::json;

use crate::{Error, Result, process};

const LIB: &str = include_str!("../../../vendor/ejs/yt.solver.lib.min.js");
const CORE: &str = include_str!("../../../vendor/ejs/yt.solver.core.min.js");
/// What yt-dlp puts between the two scripts: `require` for the bundled parser and printer, and
/// `structuredClone` for runtimes without it.
const GLUE: &str = r#"
function require(name) { const found = (lib?.lib ?? lib)[name]; if (!found) { throw "Missing library: " + name; } return found; }
if (typeof structuredClone !== "function") { var structuredClone = (x) => JSON.parse(JSON.stringify(x)); }
"#;

/// Fastest first. Each is looked up next to ytm's executable, then on `PATH`.
const RUNTIMES: &[(&str, &[&str])] =
    &[("deno", &["run", "--no-config", "--no-prompt", "--no-code-cache"]), ("node", &[]), ("qjs", &["--script"])];

/// The player cut down to its challenge functions, as code for the engine.
pub(super) fn preprocess(player: &str, scratch: &Path) -> Result<String> {
    let (runtime, args) = find_runtime().ok_or_else(|| {
        Error::Challenge("needs a JavaScript runtime to read YouTube's player: install Deno, Node or QuickJS".into())
    })?;
    let input = json!({ "type": "player", "player": player, "requests": [], "output_preprocessed": true });
    let script = format!(
        "{LIB}\n{GLUE}\n{CORE}\nvar INPUT = {input};\nconsole.log(JSON.stringify(jsc.default(INPUT).preprocessed_player));\n"
    );
    // QuickJS cannot run a script from stdin, so all runtimes get a file.
    let path = scratch.join(format!("preprocess-{}.js", std::process::id()));
    std::fs::write(&path, script)?;
    let output = process::helper_at(&runtime).args(args).arg(&path).output();
    std::fs::remove_file(&path).ok();
    let output = output?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(Error::Challenge(format!("{} failed: {}", runtime.display(), stderr.trim())));
    }
    Ok(serde_json::from_slice(&output.stdout)?)
}

fn find_runtime() -> Option<(PathBuf, &'static [&'static str])> {
    RUNTIMES.iter().find_map(|(name, args)| Some((process::find(name)?, *args)))
}
