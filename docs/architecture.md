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
        streams["Streams: track ID → audio URL"]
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
    streams --> rustypipe & ytdlp["yt-dlp"]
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

YouTube Music has no public API. ytm uses InnerTube, YouTube's internal API, through two resolvers:

| Resolver | Advantage | Problem |
| --- | --- | --- |
| rustypipe | In-process and fast | YouTube breaks it until a release catches up. Without a PO token, googlevideo.com serves only the first MiB, so ytm requests one byte past that limit before it trusts a URL. |
| yt-dlp | Fixes land within hours. With the session it gets Premium formats (774: Opus, about 256 kbps). | A subprocess that takes seconds |

When the user is signed in, ytm uses yt-dlp. When rustypipe fails, ytm uses only yt-dlp for 30 minutes. `Streams` caches each URL until shortly before it expires, and the app resolves the next track while the current one plays, so "next" is instant.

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
| Helpers | yt-dlp and Deno or Node on `PATH` | `yt-dlp.exe` and `deno.exe` next to `ytm.exe`, started without a console window. A helper next to the executable wins on any platform. |
| Console | Normal | Release builds use the GUI subsystem; `ytm login` attaches to the terminal it runs from |
| C runtime | System | Linked into `ytm.exe` (`.cargo/config.toml`) |
