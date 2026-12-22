# Architecture

## Crates

```mermaid
flowchart TB
    subgraph ytm["crates/ytm"]
        main["main.rs"]
        ui["ui/"]
        app["app/"]
        cli["cli.rs"]
    end
    subgraph core["crates/ytm-core"]
        client["Client"]
        catalog["Catalog"]
        streams["Streams"]
        innertube["innertube"]
        challenge["challenge"]
        preprocess["preprocess"]
        engine["engine"]
        auth["auth"]
        library["Library"]
        artwork["Artwork"]
        player["Player"]
        media["MediaControls"]
    end
    main --> app & ui & cli
    ui --> app
    app --> client & player & media
    cli --> client
    client --> catalog & streams & auth & library & artwork
    catalog & auth --> rustypipe["rustypipe"]
    streams --> innertube & challenge & ytdlp["yt-dlp"]
    innertube --> rustypipe
    challenge --> preprocess & engine
```

`ytm-core` has no UI dependency. `Client` owns the tokio runtime and rustypipe client; methods block. `ui/` holds pure views over `&State`; `app/` holds state and actions. Sign-in/out go through `Client` because both clear cached URLs.

## Threads

```mermaid
sequenceDiagram
    participant UI as UI (Rune)
    participant Pool as task pool
    participant Core as ytm-core
    participant Mpv as mpv
    UI->>Pool: spawn(work)
    Pool->>Core: streams().resolve(id)
    Core-->>Pool: Stream
    Pool->>Mpv: player.load(stream)
    Pool->>UI: AppHandle::update
    Mpv-->>UI: Live<f32> progress (~15/s)
    Mpv->>UI: AppHandle::update on duration, pause, end
```

- UI thread never waits on network or disk; `app::spawn` returns results via `AppHandle::update`.
- Search uses Rune's `Latest`: debounced, newest answer wins.
- Progress uses `Live` values; the bar updates without `view`.
- A play sequence number discards stale requests after a newer click.

## Streams

YouTube Music has no public API. ytm sends InnerTube player requests:

|Session|Client|Formats|Notes|
|---|---|---|---|
|Signed in|`web_music` (`WEB_REMIX`) + session|774 Opus, ~256 kbps with Premium|No PO token|
|Signed out|`VISIONOS`|251 Opus, ~130 kbps|No PO token. Some visitor IDs refuse ranges past 1 MiB; ytm retries with a fresh ID (max four). TV clients fail.|

URLs carry challenges `n` (wrong values throttle) and `sig` (missing values fail). Player script: ~3 MB, changes weekly.

ytm uses yt-dlp/ejs solvers (Unlicense, vendored in `crates/ytm-core/vendor/ejs/`):

1. Once per player version, an external JS runtime (next to `ytm`, then `PATH`) extracts both functions; cache `players/`, newest three.
2. Embedded QuickJS (rquickjs) thread answers in under 1 ms.

```mermaid
sequenceDiagram
    participant S as Streams
    participant I as iframe_api
    participant C as players/ cache
    participant R as JS runtime
    participant E as QuickJS
    participant A as Player API
    participant M as mpv
    S->>I: player version (every 30 min)
    alt new version
        S->>C: find .js/.sts
        alt cached
            C-->>S: player, signatureTimestamp
        else
            S->>S: fetch base.js
            S->>R: preprocess (yt-dlp/ejs)
            R-->>S: challenge functions
            S->>C: write .js/.sts
        end
        S->>E: load (~0.6 s)
    end
    S->>A: request (web_music signed in, VISIONOS signed out)
    A-->>S: formats
    S->>E: solve n, sig
    E-->>S: <1 ms
    S->>A: URL with answers
    S->>M: play URL
```

|Step|Time|
|---|---|
|Preprocess new player (Node/Deno/`qjs` 0.18)|0.69/0.76/4.5 s|
|Load player in QuickJS|~0.6 s|
|Answer `n`, `sig`|<1 ms|
|Resolve track, ytm cache|0.12–0.18 s|
|Resolve track, yt-dlp + Deno/QuickJS|~5/~15 s|

On failure, `Streams` falls back to yt-dlp, with `--js-runtimes quickjs:<path>` when `qjs.exe` is next to `ytm.exe`. URLs cache in memory and `streams/urls.json`. The next track resolves during playback, hovered rows after 150 ms (max two). `Streams::warm_up` runs at startup off the UI thread.

### Caches

```mermaid
flowchart LR
    r["resolve(id)"] --> a{"audio cached?"}
    a -- yes --> f["file (~60 µs)"]
    a -- no --> m{"URL cached?"}
    m -- yes --> u["URL"]
    m -- no --> d{"urls.json valid?"}
    d -- yes --> u
    d -- no --> n["player API (~0.15 s) or yt-dlp"]
    n --> u
    p["playing"] --> k["keep(id): 10 MiB ranges"]
    k --> af["audio file"]
```

- **URLs:** `streams/urls.json`: track ID → URL, user agent, gain, expiry. Sign-in/out clear it.
- **Audio:** played tracks only, never prefetched. Write `.part`, rename when complete; failure leaves nothing. Above 2 GiB, least recently played evict first. Cached tracks play from disk, no network.

rquickjs 0.9 is pinned to rustypipe's version; two QuickJS builds in one binary clash on C symbols.

## Sign-in

Google turned off TV device-code flow for third-party clients and blocks embedded web views, so ytm signs in through a real browser.

```mermaid
sequenceDiagram
    participant Y as ytm
    participant W as Chromium (private profile)
    participant G as Google
    Y->>W: --user-data-dir=<private> --remote-debugging-port=0 --app=<sign-in URL>
    W->>G: user signs in (2FA)
    G-->>W: redirect to music.youtube.com, LOGIN_INFO cookie
    loop every 0.5 s
        Y->>W: Storage.getCookies
    end
    Y->>W: Browser.close
    Y->>Y: keep youtube.com cookies (mode 600)
```

`auth/browser.rs` finds Chromium, Chrome, Brave, Edge or Vivaldi on `PATH` on Linux; on Windows also in Program Files and Local AppData (Edge ships with Windows). A private profile keeps user cookies untouched; Chrome and Edge on Windows would rotate a shared session. `ytm login cookies.txt` works without a browser.

Only youtube.com cookies are kept, in rustypipe's cache and `cookies.txt`, owner-readable.

## Media keys

Media keys must work while another app has focus, so ytm uses OS media controls.

|Platform|Service|Code|
|---|---|---|
|Linux|MPRIS on D-Bus, `org.mpris.MediaPlayer2.ytm`|`media_controls/linux.rs` (souvlaki)|
|Windows|System Media Transport Controls|`media_controls/windows.rs`|

SMTC needs the window handle, which Rune does not expose, so ytm drives `MediaPlayer` directly and disables automatic command handling. Commands go from a system thread to the UI thread via `AppHandle::update`. The app publishes track and playback state; widgets interpolate position.

Focused-window media keys are handled on Linux only (`MediaControls::OWNS_FOCUSED_KEYS`); on Windows they also reach SMTC.

## Platforms

||Linux|Windows|
|---|---|---|
|Files|XDG: `~/.local/share/ytm`, `~/.cache/ytm`|`%LOCALAPPDATA%\ytm`|
|Private files|Mode 600|Per-user folder restricts them|
|libmpv|System `libmpv.so`|`libmpv-2.dll` next to `ytm.exe`; `MPV_LIB_DIR` at build|
|Helpers|`yt-dlp` + Deno/Node/Bun/`qjs` on `PATH` (runtime only for new players)|`yt-dlp.exe`, `qjs.exe` next to `ytm.exe`, no console. A helper next to the executable wins everywhere.|
|Console|Normal|GUI; `ytm login` attaches to terminal|
|C runtime|System|Linked into `ytm.exe`|
