# Architecture

## Crates

```mermaid
flowchart TB
    subgraph ytm["crates/ytm (binary)"]
        main["main.rs: AppSpec, CLI dispatch"]
        ui["ui/: views, pure functions of &State"]
        app["app/: State and actions"]
        cli["cli.rs: login, logout"]
    end
    subgraph core["crates/ytm-core (library, no UI)"]
        client["Client"]
        catalog["Catalog: search, radio, liked"]
        streams["Streams: track ID → audio URL, URL cache"]
        innertube["innertube: player API request"]
        challenge["challenge: player versions, n and sig answers"]
        preprocess["challenge/preprocess: external JS runtime"]
        engine["challenge/engine: embedded QuickJS thread"]
        auth["auth: sign-in, session storage"]
        library["Library: play history (SQLite)"]
        artwork["Artwork: album art disk cache"]
        player["Player: libmpv"]
        media["MediaControls: MPRIS / SMTC"]
    end
    main --> app & ui & cli
    ui --> app
    app --> client & player & media
    cli --> client
    client --> catalog & streams & auth & library & artwork
    catalog & auth --> rustypipe["rustypipe (InnerTube)"]
    streams --> innertube & challenge & ytdlp["yt-dlp (fallback)"]
    innertube --> rustypipe
    challenge --> preprocess & engine
```

`ytm-core` knows nothing about Rune, so it can be tested and reused without a window. `Client` owns the one tokio runtime and the one rustypipe client, and gives each service a handle to them. Its methods block. Sign-in and sign-out go through `Client` rather than a public auth service, because they also drop stream URLs that belong to the previous session.

## Threads

```mermaid
sequenceDiagram
    participant UI as UI thread (Rune)
    participant Pool as Rune task pool
    participant Core as ytm-core (blocking)
    participant Mpv as mpv threads
    UI->>Pool: spawn(work)
    Pool->>Core: client.streams().resolve(id)
    Core-->>Pool: Stream
    Pool->>Mpv: player.load(stream)
    Pool->>UI: AppHandle::update(|state| ...)
    Mpv-->>UI: Live<f32> progress, about 15 per second, without running view
    Mpv->>UI: AppHandle::update on duration, pause, end of track
```

- The UI thread never waits on the network or the disk. Handlers start work with `app::spawn` and the result comes back through `AppHandle::update`.
- Search uses Rune's `Latest`: requests are debounced, and only the newest answer lands.
- Playback progress goes into `Live` values, so the progress bar moves without running `view`.
- Each play request has a sequence number. When the user clicks again before a stream resolves, the old request sees a newer number and does not load.

## Streams

YouTube Music has no public API. ytm makes the player request itself through InnerTube:

| Session | Client | Formats | Notes |
| --- | --- | --- | --- |
| Signed in | `web_music` (`WEB_REMIX`), through rustypipe with the session | 774 (Opus, about 256 kbps) with Premium | No PO token needed |
| Signed out | `VISIONOS` | 251 (Opus, about 130 kbps) | No challenges and no PO token. YouTube puts some visitor IDs in an experiment that refuses ranges past the first MiB, so ytm requests one range past it and gets a fresh visitor ID when it fails (up to four times). The TV client does not work: rustypipe's version gets "The page needs to be reloaded", and the current one returns server-driven (SABR) streams without URLs. | Stream URLs then carry two JavaScript challenges that only YouTube's player script can answer: `n`, which YouTube throttles to a crawl when wrong, and `sig`, without which some URLs are refused. The player script is about 3 MB and changes every week or two.

ytm answers the challenges with yt-dlp's solver scripts (yt-dlp/ejs, Unlicense, vendored in `crates/ytm-core/vendor/ejs/`) in two steps:

1. Once per player version, the external runtime found next to `ytm` (then on `PATH`) parses the player and cuts out the two functions. The result is cached in the cache folder under `players/`, newest three kept.
2. An embedded QuickJS (rquickjs) on its own thread keeps those functions loaded. Each answer takes less than a millisecond.

```mermaid
sequenceDiagram
    participant Streams as Streams
    participant Iframe as iframe_api
    participant Cache as players/ cache
    participant Runtime as Deno / Node / qjs
    participant Engine as QuickJS thread
    participant API as Player API
    participant Mpv as mpv
    Streams->>Iframe: get player version (checked every 30 minutes)
    alt new player version
        Streams->>Cache: find the player .js and .sts files
        alt cached
            Cache-->>Streams: preprocessed player and signature timestamp
        else not cached
            Streams->>Streams: download base.js, read signatureTimestamp
            Streams->>Runtime: preprocess player with yt-dlp/ejs solver
            Runtime-->>Streams: challenge functions
            Streams->>Cache: write the player .js and .sts files
        end
        Streams->>Engine: load player (about 0.6 s)
    end
    Streams->>API: player request with signatureTimestamp (web_music signed in, VISIONOS signed out)
    API-->>Streams: adaptive formats
    Streams->>Streams: pick best audio (774 Opus ~256 kbps with Premium, else 251 ~130 kbps)
    Streams->>Engine: solve n and sig
    Engine-->>Streams: answers (< 1 ms)
    Streams->>Streams: put answers in the URL
    Streams->>Mpv: play URL
```

| Step | Measured time |
| --- | --- |
| Preprocess a new player with Node | 0.69 s |
| Preprocess a new player with Deno | 0.76 s |
| Preprocess a new player with QuickJS `qjs` 0.18 | 4.5 s |
| Load the preprocessed player in the embedded QuickJS | about 0.6 s |
| Answer `n` and `sig` in the embedded QuickJS | under 1 ms |
| Resolve a track with ytm (cached player) | 0.12–0.18 s |
| Resolve a track with yt-dlp and Deno | about 5 s |
| Resolve a track with yt-dlp and QuickJS | about 15 s |

yt-dlp repeats the preprocessing for every track, which is where its seconds per track go. ytm preprocesses once per player version and answers from memory after that.

When the direct path fails, `Streams` falls back to yt-dlp. When `qjs` ships next to `ytm.exe`, ytm starts yt-dlp with `--js-runtimes quickjs:<path>`, because yt-dlp does not find QuickJS on its own. `Streams` caches each URL until shortly before it expires, in memory and on disk, so a click on a recent track stays instant after a restart. The app resolves the next track while the current one plays, and a row under the pointer for 150 ms (at most two at a time), so a click rarely waits for the network. `Streams::warm_up` prepares the current player at startup, off the UI thread, so the first track does not wait for it.

### Caches

```mermaid
flowchart LR
    resolve["Streams::resolve(id)"] --> audio{"audio/&lt;id&gt; on disk?"}
    audio -- yes --> file["local file (about 60 µs)"]
    audio -- no --> memory{"URL in memory?"}
    memory -- yes --> url["URL"]
    memory -- no --> disk{"URL in streams/urls.json, not expired?"}
    disk -- yes --> url
    disk -- no --> network["player API (about 0.15 s), or yt-dlp"]
    network --> url
    play["track starts playing"] --> keep["Streams::keep(id): download in 10 MiB ranges"]
    keep --> audiofile["audio/&lt;id&gt;.webm or .m4a"]
```

- **URLs:** `streams/urls.json` maps track IDs to URL, user agent, gain and expiry. Sign-in and sign-out clear it, because URLs belong to the session that resolved them.
- **Audio:** only tracks that play are downloaded, never prefetched ones, so hovering a list costs no megabytes. A download writes a `.part` file and renames it when complete; a failure leaves nothing. When the folder passes 2 GiB, the least recently played files go first. A track you played before starts from disk, with no network and no challenges.

ytm pins rquickjs 0.9 because rustypipe uses the same version. Two QuickJS builds in one binary clash on C symbols, so rquickjs cannot move to a newer release until rustypipe does.

## Sign-in

Google turned off the TV device-code flow for third-party clients and blocks sign-in inside embedded web views. So ytm does what other desktop clients do: it signs in through a real browser and keeps that browser's YouTube cookies.

```mermaid
sequenceDiagram
    participant Ytm as ytm
    participant Window as Chromium (private profile)
    participant Google
    Ytm->>Window: --user-data-dir=<private> --remote-debugging-port=0 --app=<sign-in URL>
    Window->>Google: the user signs in, with 2FA
    Google-->>Window: redirect to music.youtube.com, LOGIN_INFO cookie
    loop every 0.5 s
        Ytm->>Window: DevTools Storage.getCookies
    end
    Ytm->>Window: Browser.close
    Ytm->>Ytm: keep youtube.com cookies (mode 600)
```

The sign-in window is the one way in on every platform. `auth/browser.rs` finds a Chromium-family browser: on `PATH` on Linux, and in Program Files or Local AppData on Windows, where Edge is always present. Only ytm uses the window's profile, so nothing rotates its cookies, and the session lasts. When it expires, signing in again takes one click, because Google remembers the account.

ytm does not read the user's everyday browser profile. On Windows, Chrome and Edge bind their cookies to the browser itself, and the browser rotates a shared session under ytm. A cookies.txt file (`ytm login cookies.txt`) is the fallback for machines without a browser.

ytm keeps only youtube.com cookies. It writes them to rustypipe's cache (for API calls) and to `cookies.txt` (for yt-dlp). Only the user can read these files.

## Media keys

Media keys must work while another app has focus, so ytm registers with the operating system's media controls instead of reading keys in its own window.

| Platform | Service | Code |
| --- | --- | --- |
| Linux | MPRIS over D-Bus, as `org.mpris.MediaPlayer2.ytm`. Desktops route media keys to the active MPRIS player (Omarchy's shell, GNOME, KDE, `playerctl`). | `media_controls/linux.rs`, through souvlaki |
| Windows | System Media Transport Controls. They receive the media keys and show the media flyout. | `media_controls/windows.rs` |

On Windows, the usual way to get the controls needs the app's window handle, which Rune does not expose. A `MediaPlayer` has controls of its own. ytm turns off its automatic command handling and drives the controls directly.

Commands arrive on a system thread and go to the UI thread through `AppHandle::update`. The app publishes the track when it starts, and the state when playback plays, pauses, stops or seeks. Media widgets move the position on their own between those updates.

A media key pressed in ytm's own window also reaches the Windows controls, so the app handles focused media keys only on Linux. There, the desktop grabs the keys it routes to MPRIS, and a key that reaches the window went nowhere else (`MediaControls::OWNS_FOCUSED_KEYS`).

## Platforms

| | Linux | Windows |
| --- | --- | --- |
| Files | XDG: `~/.local/share/ytm`, `~/.cache/ytm` | `%LOCALAPPDATA%\ytm` |
| Private files | Created with mode 600 | The per-user app data folder already restricts them |
| libmpv | System `libmpv.so` | `libmpv-2.dll` next to `ytm.exe`; `MPV_LIB_DIR` at build time |
| Helpers | `yt-dlp` and one of Deno, Node or `qjs` on `PATH`. The runtime is needed only to preprocess a new player. | `yt-dlp.exe` and `qjs.exe` next to `ytm.exe`, started without a console window. A helper next to the executable wins on any platform. |
| Console | Normal | Release builds use the GUI subsystem; `ytm login` attaches to the terminal it runs from |
| C runtime | System | Linked into `ytm.exe` (`.cargo/config.toml`) |
