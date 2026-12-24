# Blood rewrite review

Scope: `app/`, `model/`, `innertube/`, `auth/`, `player/` (+ `mpv_shim.c`), `mpris/` (+ `dbus_shim.c`), `theme/`.
Reference: Rust `ytm` at `2233273` (v0.1.2, includes Set-Cookie session merging, range retries, early-end retry).
Reviewed tree: `/home/hedi/Work/worktrees/ytm/blood-work/review/blood`, 10,658 lines (9,690 Blood + 968 C across the dirs above).
No code was changed. A throwaway probe test for `write_text` mode was run and removed.

## Verification run

- `blood check app auth innertube player mpris theme` -> `ok: check`
- `blood lint app auth innertube player mpris theme` -> `ok: 0 lint findings`
- `blood lint --dead app auth innertube player mpris theme` -> 18 dead definitions (140 lines) + 5 tests-only definitions (187 lines)
- `blood test model auth innertube player mpris theme` -> 44 picked / 44 passed
- `(cd app && blood test .)` -> 17 picked / 17 passed (9 cached)
- Probe: `std.sys.write_text` creates mode `0644` (assert `0600` failed: `384 != 420`); removed afterwards
- `auth/sqlite_probe_tests.blood:5` passed only because `/tmp/opencode/blood/library-copy.db` exists on this host

## Security and correctness findings

### High

#### H1. YouTube player JS is executed in Node with full user privileges (`innertube/player.blood:198-255, 309-367`)

**Why.** `preprocess_player` runs remote `base.js` in Node (same as Rust preprocessing), but Blood also re-executes the preprocessed player in Node on **every** challenge solve (`solve_script`: `Function('_result', PREPROCESSED)(SOLVERS)`). Node gives that code `fs`, `child_process`, `net` and the inherited environment. A malicious/compromised `base.js` (or a TLS MITM: TLS is pure-Blood and unaudited per README) can read `~/.local/share/ytm*/cookies.txt` and exfiltrate it. Rust solves in embedded QuickJS with 256 MiB memory limit, 48 MiB stack, 20 s interrupt and no host bindings (`crates/ytm-core/src/stream/challenge/engine.rs:13-19,123-132`). Also `run_node` inherits the environment and has no fs restriction.

**Fix (minimal hardening; preferred fix is an embedded engine via a C shim like `mpv_shim.c`, matching Rust's memory/stack/timeout limits):**

```diff
--- a/innertube/player.blood
+++ b/innertube/player.blood
@@ -198,7 +198,19 @@
-priv fn run_node(script: str, args: Vec<str>, timeout_ns: u64) -> str needs { std.sys.Process } fails { Error } {
+priv fn run_node_reads(script: str, args: Vec<str>, reads: Vec<str>, timeout_ns: u64) -> str needs { std.sys.Process } fails { Error } {
     let cmd = std.sys.command("node")
+    cmd.env = .Some([])
+    std.sys.arg(mut cmd, "--permission")
+    std.sys.arg(mut cmd, "--max-old-space-size=256")
+    std.sys.arg(mut cmd, "--allow-fs-read=$script")
+    for p in reads {
+        std.sys.arg(mut cmd, "--allow-fs-read=$p")
+    }
     std.sys.arg(mut cmd, script)
@@
-priv fn preprocess_player(...) {
+priv fn preprocess_player(...) {
@@
-    let output = run_node(script_path, [], 90_000_000_000)?
+    let output = run_node_reads(script_path, [], [], 90_000_000_000)?
@@
-    let output = run_node(solve_path, [code_path, req], 30_000_000_000)?
+    let output = run_node_reads(solve_path, [code_path, req], [code_path], 30_000_000_000)?
```

Note: Node's permission model is defence in depth, not a sandbox guarantee. Do not ship remote JS execution in Node as the long-term design; add a QuickJS (or similar) C shim with explicit memory/time limits and no fs/network bindings for `solve`, and restrict `preprocess` the same way.

#### H2. Solver JS is loaded relative to the process working directory (`innertube/player.blood:179-192`)

**Why.** `find_ejs_dir` accepts `innertube/vendor/ejs`, `blood/innertube/vendor/ejs`, `crates/ytm-core/vendor/ejs`, `../crates/ytm-core/vendor/ejs` relative to `cwd`. Starting `ytm` from any directory that contains those paths (or a directory an attacker can write, e.g. an extracted archive) makes the app execute attacker-controlled `yt.solver.lib.min.js`/`core` in Node. `YTM_BLOOD_EJS` is also trusted verbatim. Rust embeds these files at compile time (`include_str!`, `challenge/preprocess.rs:11-12`).

**Fix.** Resolve from the executable, never `cwd`; only allow explicit absolute, user-owned override.

```diff
--- a/innertube/player.blood
+++ b/innertube/player.blood
@@ -179,8 +179,14 @@
 priv fn find_ejs_dir() -> str needs { std.sys.Fs, std.sys.Env } fails { Error } {
     if std.sys.Env.var("YTM_BLOOD_EJS") is .Some(custom) {
-        if custom.len() > 0 && file_exists("$custom/yt.solver.lib.min.js") {
+        if custom.starts_with("/") && !custom.contains("..") && file_exists("$custom/yt.solver.lib.min.js") {
             return custom
         }
     }
-    let candidates = ["innertube/vendor/ejs", "blood/innertube/vendor/ejs", "crates/ytm-core/vendor/ejs", "../crates/ytm-core/vendor/ejs"]
+    let exe = std.sys.Fs.read_link("/proc/self/exe") catch { std.sys.IoError { .. } => "" }
+    let dir = match std.path.parent_view(exe) {
+        Option.Some(v) => v.to_owned(),
+        Option.None => "",
+    }
+    if dir.len() > 0 {
+        let candidates = ["$dir/ejs", "$dir/../share/ytm/ejs", "$dir/../innertube/vendor/ejs"]
+        for c in candidates {
+            if file_exists("$c/yt.solver.lib.min.js") { return c.clone() }
+        }
+    }
-    for c in candidates {
-        if file_exists("$c/yt.solver.lib.min.js") {
-            return c.clone()
-        }
-    }
     fail Error.Challenge { detail: "ejs solver files not found" }
 }
```

Better: install the solver next to the executable with a compile-time path or embed it, as Rust does.

#### H3. Untrusted `expiresInSeconds` traps the app with integer overflow (`innertube/player.blood:565-574`)

**Why.** `lifetime` is parsed from the YouTube JSON with `parse_u64_opt`, which accepts `u64::MAX`. Blood checks `+` and traps `integer_overflow` by default (`references/traps.md`). `current_secs() + adjusted` traps/aborts the process on a large or malformed `expiresInSeconds` value (bad response, proxy, or compromised CDN). Rust uses `Duration` and only saturates `saturating_sub` (`innertube.rs:67-78`).

**Fix.**

```diff
--- a/innertube/player.blood
+++ b/innertube/player.blood
@@ -570,7 +570,10 @@
-    let adjusted = if lifetime > EXPIRY_MARGIN_SECS { lifetime - EXPIRY_MARGIN_SECS } else { 0 }
-    let expires_at = current_secs() + adjusted
+    let adjusted = if lifetime > EXPIRY_MARGIN_SECS { lifetime - EXPIRY_MARGIN_SECS } else { 0 }
+    // Cap absurd server values at 7 days; saturate the addition.
+    let capped = if adjusted > 604800u64 { 604800u64 } else { adjusted }
+    let now = current_secs()
+    let expires_at = try { now + capped } catch { std.Overflow {} => now }
     ytm.model.Stream {
```

Audit the same pattern for other untrusted JSON numbers; current parsers (`parse_duration`, `parse_player_id`, `signature_timestamp`, `parse_u64_opt`) already bound values. `mpris/dbus_shim.c` has the C analogue (M4).

#### H4. Sign-in/sign-out does not invalidate caches or in-flight results (`app/state.blood:838-908`; parity with Rust v0.1.2 `Streams::invalidate`)

**Why.** Rust `Client::sign_out`/`sign_in_*` call `streams.invalidate()` (`crates/ytm-core/src/client.rs:162-188`), which clears memory URLs, tracking, `signed_out_tracks`, `recent_refreshes`, and the persisted `urls.json`. Blood `Msg.SignOut` only sets `signed_in=false`, clears `saved`, and requests home. It does not clear:
- `s.streams` (in-memory signed-in stream URLs keep playing after sign-out),
- `streams/urls.json` (persisted URL cache keeps serving the signed-in client's URL),
- `s.session` (stays populated), `s.results`, collection, history,
- sequence counters. An in-flight signed-in `Job.Search`/`Job.ResolveStream` still has the current `seq`/`gen` and its result is accepted after sign-out (`Msg.SearchLoaded` line 861, `StreamReady` line 893, `CollectionLoaded` line 652, `HomeLoaded` line 874).

**Fix.** Bump all sequence/generation counters, clear session-dependent state, add a cache-clear job (or pass `Fs` to the step; worker already has `Fs`).

```diff
--- a/app/state.blood
+++ b/app/state.blood
@@ -56,6 +56,7 @@
     Collection { seq: u64, id: str, session: Option<ytm.auth.Session> }
     ReloadAuth
+    ClearUrlCache
     Quit
@@ -851,10 +852,25 @@
         Msg.SignOut => {
             s.signed_in = false
+            s.session = .None
             s.status = "Signed out"
             s.saved.clear()
+            s.streams.clear()
+            s.results = .None
+            s.search_loaded = false
+            s.search_waiting = false
+            s.query = ""
+            s.collection = .None
+            s.collection_loaded = false
+            s.collection_tracks.clear()
+            s.history.clear()
+            s.home_seq += 1
+            s.search_seq += 1
+            s.collection_seq += 1
+            s.library_seq += 1
+            s.play_gen += 1
+            s.player_ops.push(PlayerOp.Stop)
+            s.player_loaded_id = ""
+            s.jobs.push(Job.ClearUrlCache)
             if s.live {
                 request_home(mut s)
                 request_library(mut s)
             }
         }
--- a/app/effects.blood
+++ b/app/effects.blood
@@ -268,6 +268,9 @@
             Job.ReloadAuth => { ... }
+            Job.ClearUrlCache => {
+                let _ = ytm.auth.remove_if_exists(ytm.auth.url_cache_path())
+            }
             Job.Home { .. } => ...
```

Also bump the same counters and clear `s.streams` on `Msg.SignIn` (lines 838-849) and in `Msg.AuthLoaded` when the session changes (lines 915-926). `Msg.SignOut` should actually delete the session cookie file once sign-out exists (Rust `Auth::sign_out` removes `cookies.txt` and `sign_in_profile`).

#### H5. One serial worker thread blocks all UI work and window close can hang up to ~90 s (`app/live.blood:157-160, 189-194, 214-216, 257-258`; `app/effects.blood:259-278`)

**Why.** `worker_loop` processes jobs strictly one at a time. Job timeouts are `Node preprocess` 90 s (`player.blood:248`), `Node solve` 30 s (`player.blood:340`), `yt-dlp` 30 s (`player.blood:928`), each HTTP probe/client up to 60 s. Consequences:
- a stream resolution, player preprocess, or yt-dlp fallback blocks search, home, collection, and artwork jobs behind it (search can sit unanswered for minutes while a track plays);
- the queue is unbounded (`Channel.unbounded`), so fast typing queues stale searches that still run serially and delay the latest one;
- on window close, `run_gui` sends `Job.Quit` and `join_ok(worker)` waits for the current job (up to ~90 s). `run_live_snap` and `run_smoke_play` join the same way.
Rust uses a task pool with independent tasks and cancellable/latest results (`docs/architecture.md`).

**Fix.** Do not serialize all jobs behind one worker. Minimal: separate worker channels per job class (stream vs browse vs art), or fork a task per job with a semaphore/pool; make stale jobs cheap to skip. Ensure quit cancels in-flight work (kill child processes) or join with a bounded wait and detach. For search, keep only the latest pending job (replace/clear queued search jobs when a newer `search_seq` is pushed) instead of appending every debounce.

```diff
--- a/app/effects.blood
+++ b/app/effects.blood
@@ -259,25 +259,28 @@
 pub fn worker_loop(...) {
     loop {
         let job = jobs.recv() catch { std.sync.ChannelClosed {} => break }
         match move job {
             Job.Quit => break,
-            Job.Home { .. } => worker_home(..),
-            Job.Search { .. } => worker_search(..),
+            Job.Search { seq, .. } => {
+                // drain stale searches already queued before doing network work
+                if seq < latest_search.load(Ordering::Relaxed) { continue }
+            }
+            ...
         }
     }
 }
```

Pair this with a cancellation flag checked by the loop and by `run_live_snap`/`run_gui` before join. Larger fix: dispatch each job with `std.tasks.PoolTasks` (or `fork` per job with a bounded concurrency counter) so browse/search/art never wait on playback resolution.

#### H6. No Set-Cookie merging / session keep-alive (new in Rust v0.1.2; `auth/auth.blood:20-63`, `innertube/innertube.blood:52-90`, `innertube/player.blood:699-730`)

**Why.** Rust v0.1.2 added `SessionCookies` (`crates/ytm-core/src/auth/mod.rs`) and `cookies::apply_set_cookie_header` (`cookies.rs`): every YouTube response's `Set-Cookie` is merged into `cookies.txt` (respecting `Domain`, `Path`, `Max-Age`, `Expires`, deletion on empty value), written owner-only atomically, and pushed into the rustypipe client (30 s sweep + notify). Blood reads `cookies.txt` once into an immutable `Session` snapshot and ignores all response headers. Long-lived cookies (`SIDCC`, `__Secure-1PSIDTS`) expire, signed-in requests start failing, and Blood never notices. It also cannot recover if YouTube rotates session cookies mid-session.

**Fix (sketch).** Add a cookie jar module in `auth` (Blood has full HTTP response headers on `http.ClientResponse`), and have signed-in requests use a shared session that reloads/merges the jar:
- parse `set-cookie` response headers (header accessor on `ClientResponse`; `blood map --sig 'http.ClientResponse.*'`),
- merge `name=value; Domain=.youtube.com; Path=/; Max-Age=...` into the Netscape lines preserving other lines and all 7 fields, reject non-youtube domains, delete on empty/`Max-Age<=0`/expired,
- write via `ytm.auth.write_private` (0600, atomic) and return the updated `Session` to the app/worker (or reload the file before each signed-in job; the worker is single-threaded today, so a reload is race-free for now),
- log changed cookie **names** only, never values (Rust logs names in `auth/mod.rs`: `updated session cookies from response: {names}`).
Do not report this as done until a live signed-in request writes an updated `SIDCC` and the test asserts 0600.

#### H7. In-memory stream URLs ignore expiry, playback failure does not retry, and stale/range-limited URLs are not recovered (new in Rust v0.1.2; `app/state.blood:404-431, 888-908, 932-947`; `app/effects.blood:345-388`)

**Why.** Rust v0.1.2:
- adds `EndedEarly` detection in `player.rs` (duration - position > 3 s) and `retry_or_advance` in `playback.rs` (up to `MAX_STREAM_RETRIES = 2`: clears the memory cache, re-resolves, restores pause and seeks to the last position, then advances only after retries are exhausted);
- adds range-retry recovery in `stream/proxy.rs`/`source.rs` (`RANGE_ATTEMPTS = 5`, `RANGE_REFRESHES = 2`, probe refresh on stale URL 400/401/403/404/410, retry stalled/truncated bodies without truncating client output);
- `Streams::invalidate` clears `signed_out_tracks`/`recent_refreshes`.

Blood:
- `begin_stream` uses `s.streams.lookup(id)` with **no `expires_at` check** (line 421-423). A track replayed after its URL expires plays a dead URL forever; `s.streams` also has no bound.
- `handle_player_wake` maps `EndFile { reason: .Error }` to `TrackEnded` (line 374), and `Msg.TrackEnded` advances to the next track immediately. No retry, no seek-to-position, no cache invalidation.
- There is no audio proxy/range retry. One 403/truncated range mid-track ends playback and skips the track.

**Fix (Blood-side minimal):**
1. In `begin_stream`, only use `s.streams` when `expires_at == 0 || expires_at > now`; otherwise remove and resolve.
2. On mpv `EndFile Error`, retry the same track up to 2 times: clear the cache entry (memory + disk URL), push `Job.ResolveStream` with `force: true`, keep `s.playback.elapsed` and paused state, and load with seek (already partially done in `flush_player_ops` lines 312-314).
3. Add `force` to `Job.ResolveStream` / `worker_stream`: when `force`, call a new `ytm.auth.remove_url(url_cache_path(), video_id)` (or `remove_if_exists` on invalidated entry; Rust `disk_cache::remove_url`) before resolving.
4. Range retry/proxy parity is a larger feature (README lists audio cache/proxy as not done); at minimum refuse to advance on a 403-looking error until one re-resolve is attempted.

```diff
--- a/app/state.blood
+++ b/app/state.blood
@@ -421,7 +421,12 @@
     match s.streams.lookup(id) {
         .Some(stream) => {
-            s.player_ops.push(PlayerOp.Load { stream: stream, id: id, gen: gen })
+            let now = s.now_ms / 1000u64
+            if stream.expires_at == 0u64 || stream.expires_at > now {
+                s.player_ops.push(PlayerOp.Load { stream: stream, id: id, gen: gen })
+            } else {
+                s.streams.remove(id.clone())
+                s.player_ops.push(PlayerOp.Stop)
+                s.jobs.push(Job.ResolveStream { gen: gen, video_id: id, session: ..., force: true })
+            }
         }
```

Also add a retry counter to `Playback` (`retries: u32 = 0`, reset in `set_current`/`begin_stream`), and treat early EOF (duration - position > 3 s) like error in `handle_player_wake` (requires adding position/duration to `EndFile` or checking `s.playback.elapsed` + `last_end_reason`).

### Medium

#### M1. Private data files are 0644, data directories are 0755, and player cache ignores `XDG_DATA_HOME` (`innertube/player.blood:34-37,55-65,94-105,246-249,273,297-298,330`; `auth/store.blood:46-62`)

**Why.** The only atomic 0600 path is `auth.write_private` (settings and `urls.json`). All player/visitor writes use `std.sys.write_text` (confirmed mode 0644; atomic but world-readable). `visitor.json`, `player_current`, `players/*.js`, `players/*.sts`, `solve.js` and failed `preprocess-*.js` are 0644 under a directory created by `make_dir_all` (0755). Rust uses 0700 directories and 0600 files and tightens existing paths (`crates/ytm-core/src/paths.rs:196-249`; auth cookie assertions 0o600). `player.blood` also has its own `data_dir` using `HOME` only, ignoring `XDG_DATA_HOME`, while `auth` uses `XDG_DATA_HOME`: with XDG set, player/visitor cache lands in `~/.local/share/ytm-blood` and `urls.json` in `$XDG_DATA_HOME/ytm-blood/streams/urls.json`. The README's "writes only to ~/.local/share/ytm-blood" is false when `XDG_DATA_HOME` is set.

**Fix.** Reuse `ytm.auth.data_dir()` and `ytm.auth.write_private()` everywhere; tighten dirs to 0700.

```diff
--- a/innertube/player.blood
+++ b/innertube/player.blood
@@ -34,4 +34,2 @@
-priv fn data_dir() -> str needs { std.sys.Env } {
-    let home = std.sys.Env.var("HOME") ?? "."
-    "$home/.local/share/ytm-blood"
-}
+priv fn data_dir() -> str needs { std.sys.Env } { ytm.auth.data_dir() }
@@ -55,11 +53,8 @@
 priv fn set_visitor(s: VisitorState) needs { std.sys.Fs, std.sys.Env } {
     let d = data_dir()
     let path = "$d/visitor.json"
     let text = std.json.encode(s)
     let _ = try {
-        std.sys.write_text(path, text)?
+        ytm.auth.write_private(path, text)?
         true
     } catch { std.sys.IoError { .. } => false }
 }
@@ -94,9 +89,8 @@
 priv fn set_player_current(id: str, checked_at: u64) needs { std.sys.Fs, std.sys.Env } {
     let path = player_current_path()
     let text = "$id\n$checked_at\n"
     let _ = try {
-        std.sys.write_text(path, text)?
+        ytm.auth.write_private(path, text)?
         true
     } catch { std.sys.IoError { .. } => false }
 }
```

Replace `write_text` at player.blood:247,297,298,330 with `ytm.auth.write_private` too. In `auth/store.blood:46-62`, make `write_private` create/tighten missing directories with 0700 (`std.sys.Fs.create_dir_mode` when absent; for existing dirs open the directory and call `std.sys.set_file_mode(fd, 0o700)`, or at least tighten the final parent). Note `write_private` currently calls `make_dir_all` which masks nothing (0755).

#### M2. Audio quality setting, normalized volume and format preference are not wired (`innertube/player.blood:451-473`; `app/effects.blood:13-28`; `player/player.blood:134-150`; `model/model.blood:184-185`)

**Why.**
- `pick_audio_format` returns `251` immediately when present, so a signed-in response with itag `774` (Premium ~256 kbps) or `141` always plays `251` (~130 kbps). Rust `best_audio` (`innertube.rs:235-258`) picks highest bitrate for Auto (774/141), quality-specific preferences for High/Normal/DataSaver.
- `apply_loaded_settings` never stores `audio_quality` or `normalize_volume`, and `load_into` always applies `gain_db`. Rust `normalize_gain` zeroes gain when normalize is off (`playback.rs:1073`).
- `ytm.model.AudioQuality` exists but is unused; there is no quality UI path.

**Fix.**

```diff
--- a/innertube/player.blood
+++ b/innertube/player.blood
@@ -463,7 +463,4 @@
-        if itag == 251 {
-            return .Some(parsed)
-        }
         if !has_best || bitrate > best_bitrate {
```

(That alone makes Auto match Rust: pick highest-bitrate audio, 774/141 when present, 251 when signed out. For explicit quality, thread `AudioQuality` from settings through `playable_url`/`best_audio` with Rust's preference table.)

For normalize volume, add `pub normalize_volume: bool = true` to `AppState`, set it in `apply_loaded_settings`, and in `flush_player_ops`/`PlayerOp.Load` zero `stream.gain_db` when false:

```diff
--- a/app/effects.blood
+++ b/app/effects.blood
@@ -17,6 +17,7 @@
     s.playback.repeat = ...
+    s.normalize_volume = settings.normalize_volume
@@ -303,7 +304,11 @@
             PlayerOp.Load { stream, id, gen } => {
                 if s.player_handle == 0u64 { continue }
+                let mut loaded = stream.clone()
+                if !s.normalize_volume { loaded.gain_db = 0.0 }
+                let stream = loaded
                 if ytm.player.Player.load(s.player_handle, stream) {
```

#### M3. Untrusted YouTube strings are rendered raw; no `text_untrusted` exists in vendor/ui (`app/view.blood:238-240`; `app/view_search.blood:280-284, 411-419, 445-452`; `app/view_collection.blood:62-71`; `app/view_queue.blood:141-144`)

**Why.** `grep` found no `text_untrusted`/`untrusted` helper in `vendor/ui`. Titles, artist names, album names, subscribers strings, collection subtitles and `s.status` (which includes server error text) go straight to `label_styled`/`text_box`. Remote metadata can contain newlines, tab/C0 controls, bidi overrides (U+202A–U+202E, U+2066–U+2069) and very long runs; these break single-line rows, spoof filenames/artists, or force expensive layout each frame. `theme.fit_text` only truncates by width, it does not sanitize. Rust also displays raw strings, but this is a Blood-specific hardening opportunity and the review asks for it; pkg/ui already ships `ui.field_single_line` (`vendor/ui/field/field.blood:94`, maps newlines/tabs to spaces and drops C0/C1, but keeps bidi controls).

**Fix.** Add one helper in `theme` and wrap every remote label; keep the search field input untouched (TextField already normalizes).

```diff
--- a/theme/theme.blood
+++ b/theme/theme.blood
@@ -122,6 +122,22 @@
+pub fn safe_text(text: str) -> str {
+    let clean = ui.field_single_line(text)
+    let out = ""
+    let at = 0u64
+    while at < clean.len() && out.len() < 512u64 {
+        let c = std.text.decode_char(clean, at)
+        at += c.len
+        let bidi = (c.c >= 0x202au32 && c.c <= 0x202eu32) || (c.c >= 0x2066u32 && c.c <= 0x2069u32)
+            || c.c == 0x200eu32 || c.c == 0x200fu32
+        if !bidi { out.push_char(c.c) }
+    }
+    out
+}
```

Then e.g. in `app/view_search.blood:280-284` use `ytm.theme.safe_text(text.title)` (and `credits_text`, status in `view.blood:240`, collection title/subtitle in `view_collection.blood`, every `track_row` title/artist/album input). Apply before `fit_text`. Note `ui.field_single_line` is public; do not add a second pipeline.

#### M4. D-Bus shim has signed-overflow UB on client-controlled `Seek`/`SetPosition` and unbounded positions (`mpris/dbus_shim.c:81-89, 394-409, 410-423, 560-573`)

**Why.** `Seek` accepts any i64 offset from a local D-Bus caller; `int64_t target = cur + (int64_t)off;` is UB on overflow (e.g. `off = INT64_MAX`). `SetPosition` checks `pos >= 0` and a duration bound only when `duration_us >= 0`; before metadata duration is known (or `duration_us = -1`), a huge `pos` is accepted into `base_us`, and `position_us` then adds elapsed time (also unchecked). `ytm_dbus_set_playback` clamps `secs` at 1e12 -> `base_us` 1e18, close to overflow. `mpris.blood:57-60` computes duration safely for u32, but the C side trusts all i64.

**Fix.**

```diff
--- a/mpris/dbus_shim.c
+++ b/mpris/dbus_shim.c
@@
 static int64_t position_us(Handle *h) {
     if (h->status == STATUS_STOPPED) return 0;
     int64_t pos = h->base_us;
     if (h->status == STATUS_PLAYING) {
         int64_t d = now_ns() - h->anchor_ns;
-        if (d > 0) pos += d / 1000;
+        if (d > 0) {
+            int64_t add = d / 1000;
+            pos = pos > INT64_MAX - add ? INT64_MAX : pos + add;
+        }
     }
@@
     } else if (!strcmp(member, "Seek")) {
         dbus_int64_t off = 0;
@@
         if (off != 0 && h->status != STATUS_STOPPED) {
             int64_t cur = position_us(h);
-            int64_t target = cur + (int64_t)off;
+            int64_t target;
+            if (off > 0 && cur > INT64_MAX - (int64_t)off) target = INT64_MAX;
+            else if (off < 0 && cur < INT64_MIN - (int64_t)off) target = 0;
+            else target = cur + (int64_t)off;
             if (target < 0) target = 0;
             if (h->duration_us >= 0 && target > h->duration_us) target = h->duration_us;
@@
-        if (tid && pos >= 0 && h->status != STATUS_STOPPED && !strcmp(tid, h->track_path) &&
+        if (tid && pos >= 0 && pos <= 1000000000000000LL && h->status != STATUS_STOPPED && !strcmp(tid, h->track_path) &&
             (h->duration_us < 0 || (int64_t)pos <= h->duration_us)) {
```

Also clamp `base_us` in `ytm_dbus_set_playback` to the same `1e15` us cap and clamp `position_us` return to `<= duration_us` when duration known. Add tests for `INT64_MAX`/`INT64_MIN` offsets in `mpris_tests.blood`.

#### M5. yt-dlp fallback parity gaps and lost resolve path/errors (`innertube/player.blood:917-983, 1014-1093`; `app/effects.blood:183-222`)

**Why.**
- Blood runs `yt-dlp -f 251/bestaudio --no-warnings --no-playlist ...`, never passes `--cookies`, and never configures JS runtimes. Rust (`crates/ytm-core/src/stream/ytdlp.rs:13-36`) runs `--format bestaudio --get-url ... --no-js-runtimes --js-runtimes <each>`, passes `--cookies` when signed in, and finds helpers next to the executable first.
- No `video_id` validation: `video_id` goes directly into `https://music.youtube.com/watch?v=$video_id` and into the JSON/URL cache keys. A malformed id containing `&`/newlines changes the yt-dlp URL. (JSON bodies are escaped; yt-dlp URL is not.)
- `worker_stream` calls `ytm.innertube.stream`/`stream_signed_in` (returns only `Stream`), discarding `StreamResult.path` and `direct_error`. The app then guesses the path from the URL cache user agent (`resolved_path` lines 183-197): a yt-dlp result whose default UA is `BROWSER_UA` is reported as `direct-web`; `StreamFailed` hardcodes `path: "yt-dlp"` even when direct resolution failed; the smoke note about unavailable errors (`live.blood:394-396`) exists only because of this. `innertube/player.blood:1081-1093` `stream_detailed`/`stream` wrappers are dead or unused by the app.

**Fix.**
- In `worker_stream`, call `ytm.innertube.stream_detailed(video_id, session)` (add a signed-in `stream_detailed_with_session` if needed) and send `path`/`direct_error` in `Msg.StreamReady`/`StreamFailed`. Delete `resolved_path` and the cache-hit heuristic.
- In `ytdlp_stream`, accept `session: Option<Session>` (or `cookies_path: Option<str>`), pass `--cookies <path>` when signed in, use `bestaudio` instead of `251/bestaudio`, and pass `--no-js-runtimes` plus `--js-runtimes` entries from the same runtime discovery Rust uses (or at least document the missing runtimes).
- Validate `video_id` before URL/process use: allow `[A-Za-z0-9_-]{1,64}` (empty/invalid -> `Error.NoStream`). Also validate in `Job.ResolveStream` input from UI.

#### M6. `player_current` id is not validated before path construction (`innertube/player.blood:89-129, 274-275, 293, 327`)

**Why.** `fresh_player_current` reads `$HOME/.local/share/ytm-blood/player_current` and returns the first line trimmed with no validation. It becomes `$dir/$id.js`, `$dir/$id.sts`, `$dir/${player.id}.js`, and the YouTube URL. If the file is corrupted or tampered (e.g. `../../...`), the app reads/writes outside `players/` or requests arbitrary paths. The iframe-parsed id is validated (8 ASCII alnum) at line 166.

**Fix.**

```diff
--- a/innertube/player.blood
+++ b/innertube/player.blood
@@ -154,6 +154,13 @@
+priv fn valid_player_id(id: str) -> bool {
+    if id.len() != 8u64 { return false }
+    let i = 0u64
+    while i < id.len() {
+        let b = id.byte(i)
+        if !std.text.is_ascii_alnum(b) { return false }
+        i += 1
+    }
+    true
+}
@@ fresh_player_current
-            let id = lines[0].trim()
-            if id.len() > 0 {
+            let id = lines[0].trim()
+            if valid_player_id(id) {
@@ load_player_impl
         let .Some(parsed) = parse_player_id(iframe) else { ... }
         id = parsed
     }
+    if !valid_player_id(id) { fail Error.Challenge { detail: "bad player id" } }
```

#### M7. Failed preprocess leaves a script with embedded player code; player cache never prunes (`innertube/player.blood:245-249, 272-301`)

**Why.** `run_node(script_path, ...)?` returns before `remove(script_path)` on failure, leaving `players/preprocess-<ns>.js` (0644) forever. `players/` grows without bound: every new player version adds ~3 MB of preprocessed JS plus `.sts`; Rust prunes to the newest 3 (`challenge/mod.rs:177-189`). Nothing removes stale players after update.

**Fix.** Remove the script on both paths and prune to 3 players after writing.

```diff
--- a/innertube/player.blood
+++ b/innertube/player.blood
@@ -247,4 +247,8 @@
-    let output = run_node(script_path, [], 90_000_000_000)?
+    let output = run_node_reads(script_path, [], [], 90_000_000_000) catch {
+        err => {
+            let _ = try { std.sys.Fs.remove(script_path)?; true } catch { std.sys.IoError { .. } => false }
+            fail err
+        },
+    }
     let _ = try { std.sys.Fs.remove(script_path)?; true } catch { std.sys.IoError { .. } => false }
@@ load_player_impl after writing code_path/sts_path
+    prune_players(dir, id)
```

Implement `prune_players` by listing `dir` (`std.sys.Fs.list`), sorting `.js` files by mtime (walk `std.sys.Fs.stat` or name timestamp), keeping the 3 newest plus the current id, removing matching `.js` and `.sts`. Also ensure `code_path`/`sts_path` writes use `write_private` (M1).

#### M8. Swallowed failures silently lose settings and hide errors (`app/effects.blood:30-49, 139-144`; `app/state.blood:669-671, 899-908`; `app/live.blood:36-46, 166-169`)

**Why.**
- `persist_settings` catches `IoError` and returns `()`; `persist_if_dirty` clears `s.settings_dirty = false` unconditionally. A failed write loses the change and is never retried or shown.
- `Msg.LibraryFailed` drops both `seq` and `message` (`on` lines 669-671); the sidebar stays empty with no status.
- `load_settings` returns defaults on any read/decode error; the next persist atomically overwrites the corrupt file (acceptable recovery, but no status and no backup).
- `open_player` returns silently if mpv fails (h == 0); the UI only shows "Playback error" after the first play attempt. `MediaControls.open` failure also silently disables MPRIS (`live.blood:166`).

**Fix.** Make `persist_settings` return `bool`/`fails { std.sys.IoError }`, clear `settings_dirty` only on success, and surface `LibraryFailed`/`open_player` failure in `s.status`; log/record MPRIS failure. Example:

```diff
--- a/app/effects.blood
+++ b/app/effects.blood
@@ -30,3 +30,3 @@
-pub fn persist_settings(s: AppState) needs { std.sys.Env, std.sys.Fs } {
+pub fn persist_settings(s: AppState) needs { std.sys.Env, std.sys.Fs } -> bool {
@@
-    let _ = try { ytm.auth.save_settings(path, settings)?; true } catch { std.sys.IoError { .. } => false }
+    try { ytm.auth.save_settings(path, settings)?; true } catch { std.sys.IoError { .. } => false }
 }
@@
-    if s.settings_dirty && !s.headless {
-        persist_settings(s)
-        s.settings_dirty = false
+    if s.settings_dirty && !s.headless {
+        if persist_settings(s) { s.settings_dirty = false }
     }
--- a/app/state.blood
+++ b/app/state.blood
@@ -669,1 +669,7 @@
         Msg.LibraryFailed { seq, message } => {
-            let _ = (seq, message)
+            if seq == s.library_seq { s.status = message }
         }
```

#### M9. Resolve probes differ from Rust v0.1.2 and mishandle short tracks/signed-in range limits (`innertube/player.blood:601-619, 732-879, 881-915`)

**Why.**
- Rust v0.1.2 probes the **last byte** using `clen` with `PROBE_RANGE` fallback on 416 (`innertube.rs:191-198`, `probe_stream`), and runs the probe off the playback critical path. Blood always requests `bytes=1048576-1114111` and `bytes=0-1023` synchronously inside resolve; a track shorter than 1 MiB returns 416 and Blood treats the visitor/URL as bad (fails or rotates 6 times). `resolve_visionos` also performs up to 6 full player requests/rotations inside a single resolve, while Rust v0.1.2 removed visitor retries from resolve and instead tracks `signed_out_tracks` with fresh-visitor fallback on ProbeFailed/Stale (`stream/mod.rs` `auth_mode`).
- Signed-in `resolve_web` has no fallback to signed-out when a track's stream refuses ranges past 1 MiB (Rust `signed_out_tracks` + `RefreshReason::ProbeFailed`). `get_visitor` stores one global visitor for both clients; a web visitor written by `resolve_web` marks `range_ok=true` without ever verifying the 1 MiB range.
- Rust v0.1.2 only probes/refreshes through the range proxy (retries bounded); Blood lacks the proxy, so a range-limited URL fails during playback (see H7).

**Fix.** Change `probe_range` to read `clen` from the URL and probe the last byte (fall back to `PROBE_RANGE` on 416), match Rust's `probe_stream` semantics; do the probe asynchronously/off critical path when possible. For signed-in resolve failure, mark the track signed-out and retry with VISIONOS fresh visitor once instead of relying only on global visitor state. This pairs with H7's retry and any future proxy.

```diff
--- a/innertube/player.blood
+++ b/innertube/player.blood
@@ +
+priv fn probe_last_byte(url: str, ua: str) -> bool needs { http.Client } {
+    let range = match find_query_param(url, "clen") {
+        Option.Some(v) => match parse_u64_opt(v) {
+            Option.Some(n) => if n > 1u64 { "bytes=${n - 1u64}-${n - 1u64}" } else { PROBE_RANGE.clone() },
+            Option.None => PROBE_RANGE.clone(),
+        },
+        Option.None => PROBE_RANGE.clone(),
+    }
+    if probe_range(url, ua, range) { return true }
+    range != PROBE_RANGE && probe_range(url, ua, PROBE_RANGE)
+}
```

#### M10. Dead code, brittle test dependency, unused package wiring

**Lint results (verified):** `blood lint --dead` reports 18 dead definitions (140 lines):
`app/effects.blood:179 file_exists`, `app/state.blood:15 Page.title`, `auth/store.blood:104 load_default_settings`, `:108 save_default_settings`, `innertube/innertube.blood:22 DATA_DIR`, `innertube/parse.blood:54 field_f64`, `:62 nested`, `:70 get_u64`, `:331 column_text_at`, `:667 strip_collection_label`, `innertube/player.blood:304 load_player`, `:1081 stream_detailed`, `theme/snapshot.blood:3 snapshot`, `theme/theme.blood:101 scaled`, `:114 format_subscribers`, `theme/widgets.blood:4 click_row`, `:11 click_row_ix`, `:18 click_col`.
Plus 5 tests-only definitions (187 lines): `ytm.auth.sqlite_table_counts`, `ytm.auth.prune_urls`, `ytm.player.MemoryState`, `memory_state`, `Player.Memory`.

**Why/fixes.**
- `app/view.blood:53-72` redefines `click_row`/`click_row_ix`/`click_col` identical to `theme/widgets.blood`; the theme copies are dead. Use `ytm.theme.click_row*` from app views and delete `app/view.blood:53-72` copies (or delete theme/widgets and keep one home). `view_search.blood` still calls raw `open_col_ix`+`on_click` instead of the helper.
- `innertube/player.blood` `load_player` and `stream_detailed` are unused by the app because `worker_stream` calls the weaker wrappers (M5). Wire `stream_detailed` in as part of the M5 fix and delete `load_player`/`DATA_DIR`/dead parse helpers; remove `theme.scaled`/`format_subscribers` if no view uses them (or wire `format_subscribers` for artist pages not yet implemented).
- `auth/sqlite_probe_tests.blood:3-11` hardcodes `/tmp/opencode/blood/library-copy.db`; it only passed here because that file happens to exist. Replace with a temp SQLite fixture created by the test (or mark ignored/remove once `ytm.auth` no longer needs `bsqlite`). `auth/sqlite_probe.blood:15` builds SQL by interpolating a table name (`SELECT count(*) FROM "$name"`); quote/validate identifiers (e.g. reject `"` and `;`) or query `sqlite_schema` only; not security-critical for a local DB but wrong practice.
- `app/package.blood:31` declares `ffi: ... symbols: ["ytm_app_*"]` with no C sources or `ytm_app_*` symbols anywhere; `offline/` and `system/` are 1-line no-op packages but are workspace members and app deps (`app/package.blood:37-38`). Remove the dead ffi block and unused stub deps (or mark them as placeholders clearly).

### Low

#### L1. `format_duration` drops hours (`model/model.blood:186-190`)

`format_duration(3725)` returns `"62:05"`; Rust returns `"1:02:05"` (`crates/ytm-core/src/model.rs:71-74`).

```diff
--- a/model/model.blood
+++ b/model/model.blood
@@ -186,5 +186,10 @@
 pub fn format_duration(secs: u32) -> str {
-    let m = secs / 60
-    let s = secs % 60
-    if s < 10 { "$m:0$s" } else { "$m:$s" }
+    let h = secs / 3600u32
+    let m = secs / 60u32 % 60u32
+    let s = secs % 60u32
+    if h > 0u32 {
+        let pad = if s < 10u32 { "0" } else { "" }
+        "$h:${if m < 10u32 { "0" } else { "" }}$m:$pad$s"
+    } else if s < 10u32 { "$m:0$s" } else { "$m:$s" }
 }
```

(Adjust string interpolation for `m < 10` to avoid nested interpolation if Blood rejects; compute a `min` string first.)

#### L2. Cookie parsing scope and expiry (`auth/auth.blood:20-63`)

Blood concatenates every `youtube.com` cookie regardless of `path` (e.g. `/tv`) or domain suffix (`accounts.youtube.com`), and ignores the expiry column; Rust `request_cookie` sends only domain `.youtube.com` + path `/` (`cookies.rs:98-112`), and the new v0.1.2 `Set-Cookie` merge handles deletion/expiry. This is a mild scope leak (extra cookies sent to music.youtube.com) and can send expired cookies. Fix: filter `domain == ".youtube.com"` (or `music.youtube.com` where needed) and `path == "/"` in `parse_cookies_txt`, and drop cookies with `expires != 0 && expires < now` (pass `now` into `parse_cookies_txt` or filter after parse; tests need updating).

#### L3. PATH-only helper resolution (`innertube/player.blood:198-204, 917-928`)

`node` and `yt-dlp` are resolved only through PATH via `std.sys.command`. Rust prefers a helper next to the executable before PATH (`process.rs:69-83`), reducing PATH-hijack exposure and matching bundled Windows/Linux installs. Fix: resolve helper path from the executable directory first (same `/proc/self/exe` logic as H2), then PATH; keep `yt-dlp` optional. Keep `/proc/self/exe` behind Linux (project is Linux-only per README).

#### L4. Unbounded caches and image-id leak (`app/state.blood:163, 174`; `app/effects.blood:84-102`; `app/live.blood:94-99, 136-138`)

`s.streams` is an unbounded Map never evicted (Rust LRU 128), `s.history` grows on every nav/collection open copying results/tracks, `s.images` grows with every cover the session views, and `upload_artwork` overwrites a map entry with a new `ui.ImageId` while dropping the old id without releasing its GPU image (and if the same URL with a different `round` flag yields two keys, old textures stay). Fix: evict oldest `streams` entries beyond 128 (on insert or after `StreamReady`), cap `history` (e.g. 32), cap `images` + call the UI image release API for replaced/evicted ids (check `blood map --sig 'ui.*Image*'`), and skip re-uploading covers already in `s.images` (currently `Artwork { url: raw, round }` keys include prefix; duplicate requests are guarded by `art_requested`, so only replace/evict is missing).

#### L5. Small correctness/parity items in app/mpv/mpris

- `app/state.blood:756-761` `Msg.StopPlayback` sets `playback.paused = true` and clears `player_loaded_id`, so `TogglePause` afterwards flips UI state but sends no `SetPaused` to mpv (player is stopped; needs `PlayTrack` to reload). Decide whether Stop should clear queue/current or leave a stopped state that can resume via re-resolve.
- `app/effects.blood:428-439` `sync_mpris` leaves the last metadata in D-Bus when the queue becomes empty; Rust/Mpris convention is `mpris:trackid = "/org/mpris/MediaPlayer2/TrackList/NoTrack"` and cleared metadata (check `mpris_tests` expectations if changing).
- `mpris/dbus_shim.c:49-61` `copy_bytes` truncates at UTF-8 boundary but allows embedded NULs (Blood strings can hold `\u0000` from JSON) so D-Bus strings truncate silently; `append_basic` return values are unchecked in `append_metadata`/`append_str_array`/`emit_props_changed`, so an append failure produces a malformed message. Reject NUL (replace/stop) in `ytm_dbus_set_metadata` or `mpris.blood`, and check `dbus_message_iter_append_basic` / `dbus_connection_send` returns. Missing `org.freedesktop.DBus.Introspectable.Introspect` (some MPRIS clients call it; Rust zbus/souvlaki implements it).
- `mpris/mpris.blood:34-109`: `MediaControls.Live` stores the handle in an `Atomic<u64>`, but the shim's Handle is not synchronized; concurrent `poll`/`close`/`set_metadata` from different threads could use-after-free. The app is currently single-threaded for MPRIS, but the interface advertises thread-safe atomics. Either document "UI thread only" or guard handles with a mutex. `ytm_dbus_poll` ignores `dbus_connection_read_write` result, so a disconnected bus leaves MPRIS dead forever with no reconnect.
- `player/player.blood:134-150` / `player/mpv_shim.c:284-347`: no early-EOF detection (Rust v0.1.2 `EndedEarly` when `duration - position > 3 s`), no mpv log file/msg-level (Rust `player.rs` writes `mpv-{slot}.log`), and `ytm_mpv_wait` accepts `timeout_seconds = +inf` (deadline inf; `mpv_wait_event(inf)` blocks until event; not currently called with inf). `ytm_mpv_last_error`/`ytm_mpv_set_string`/`ytm_mpv_get_double` are exposed but unused by Blood except status; keep or remove dead FFI surface.
- `app/view_search.blood` `collection_card`/`track_card` use `open_col_ix`+`on_click`; `collection_grid` passes `0u64`/`1u64` as `ix` for cards in each row (row_ix disambiguates rows; tests render fine; note only if changing).

#### L6. Tests/coverage notes

- `mpris_tests.blood` passes `--address=$address` as part of a shell line built without shell quoting (`drive_busctl`); test addresses are paths without spaces so fine. `cleanup_dir` runs `rm -rf` on a fixed `/tmp/opencode/mpris-<pid>-<name>` path; okay but shell-based cleanup could use `std.sys.Fs.remove_all` if exposed.
- No test covers `stream_from_response` overflow / huge `expiresInSeconds`, `fresh_player_current` bad id, path traversal, MPRIS extreme Seek offsets, `Set-Cookie` merge (feature absent), or worker cancellation. Add unit tests with fixture JSON values `"expiresInSeconds":"18446744073709551615"` (expect no trap/clamped expiry), invalid player_current, and D-Bus `INT64_MAX` Seek.

## Rust v0.1.2 parity summary (non-security)

| Rust v0.1.2 behavior | Blood status |
|---|---|
| Set-Cookie merge into cookies.txt (0600) + rustypipe cookie sync (SessionCookies) | Missing (H6) |
| Sign-in validates cookies; sign-out removes cookies/profile; invalidate clears caches | Missing; SignOut only local state (H4) |
| `best_audio` by AudioQuality (Auto=highest bitrate) | Blood hardcodes 251 first (M2) |
| `normalize_volume` gain toggle | Missing; gain always applied (M2) |
| Off-path range probe using `clen` last byte, 416 fallback | Synchronous 1 MiB probe, no clen (M9) |
| `signed_out_tracks` fallback to VISIONOS for range-limited tracks | Missing (M9) |
| Range proxy with bounded retries/refresh on stale URL | Missing entirely (README); no audio cache/proxy (H7) |
| Playback retry (2) + `EndedEarly` + resume seek/pause | Missing (H7) |
| yt-dlp `bestaudio`, cookies, JS runtime flags; exe-adjacent helper | Missing/wrong flags (M5, L3) |
| Challenges solved in embedded QuickJS with limits | Solved in full Node (H1) |
| mpv log file + msg-level | Missing (L5) |
| Cache eviction/LRU 128, image release, History cap | Unbounded (L4) |

## What works (verified by tests/lint above)

- Auth cookie parsing + SAPISIDHASH known vector; 0600 atomic settings/urls writes (`auth/store_tests.blood`).
- Search/home/collection parsing against fixtures; track shelves and collection grids render headless.
- Challenge URL answering math (n/sig), percent encode/decode, player version/sts parsing tests.
- C shims compile and pass tests: mpv play/pause/seek/stop/EOF/stop-reason over lavfi with `ao=null`; MPRIS metadata/properties/commands/signals on a private D-Bus; fake layers.
- Clean `blood check`/`blood lint`; no cookie/session values are logged anywhere in the reviewed dirs (grep for cookie/SAPISID/auth logging found only error messages; H6 fix must keep logging names only).
- `http.ClientFetchConfig.default()` is fail-closed: `allow_http=false`, `allow_private_ips=false` (`workspace.blood`/main use defaults); `mpv_shim.c` rejects NUL in names/URLs and closes pipe fds on error paths; D-Bus track path escaping is correct.

## Shared-file changes needed

None outside this file. To apply the fixes above, changes are only inside the reviewed packages (`innertube/player.blood`, `auth/auth.blood`, `auth/store.blood`, `app/state.blood`, `app/effects.blood`, `app/live.blood`, `player/player.blood`, `mpris/dbus_shim.c`, `theme/theme.blood`, `model/model.blood`, package manifests). If code owners only want the doc merged, nothing else is required.