# Architecture

## Packages

```mermaid
flowchart TB
    subgraph app["app"]
        run["run/: main loop, lanes, window"]
        view["view/: shell and pages"]
        update["update/: one file for each feature"]
        work["work/: jobs on the worker lanes"]
        state["state/: AppState, Msg, Job"]
        run --> view & update & work
        view & update & work --> state
    end
    app --> views["views/*: pages with their own state"]
    app --> offline & player & media & discord & system
    views --> theme --> ui["vendor/ui"]
    offline --> innertube --> auth & js
    system --> auth --> platform
    discord --> platform
    views & innertube & player & media & discord --> model
```

Arrows go down only. A package also uses what is below the packages it points to: `offline`, for example, uses `platform` and `model`.

| Package | Job |
| --- | --- |
| `model` | Plain data and the version |
| `platform` | Paths, private files, the log, processes, calls to the system |
| `auth` | Cookies, account, sign-in |
| `js` | QuickJS and the challenge solver |
| `innertube` | Requests to YouTube Music and their answers, streams |
| `offline` | Range proxy, audio cache, downloads, `library.db` |
| `player` | libmpv and crossfade |
| `media` | Media keys and the now-playing widget |
| `discord` | Discord status |
| `system` | Install, update, terminal commands |
| `theme` | Colors, fonts, icons, shared widgets |
| `views/*` | Pages that know nothing of the app: each has a `State` and `Msg`, and tells the app what to do with an `Intent`. `menus` has the track menu, the suggestions and the update banner. |
| `app` | The state, its updates, the jobs, the shell |

### In `app`

| Folder | Contents |
| --- | --- |
| `state/` | `AppState`, `Msg`, `Job`, and what reads or changes the state for more than one feature |
| `update/` | `update.blood` sends each `Msg` to its handler, `on_…`, in the file of its feature. A handler changes the state and queues a `Job`; it has no effects. |
| `work/` | `lanes.blood` has the queues and their workers, `jobs.blood` sends each `Job` to its `run_…` function. The answer is a new `Msg`. |
| `run/` | `loop.blood` starts and stops the lanes and runs the window or a mode without one: `--snap`, `--bench`, `--smoke-play`. `mode.blood` reads the command line. |
| `view/` | `shell.blood`, and the pages that draw `AppState` directly: home, search, collections, the queue |
| `fixtures/` | The states behind `--snap --scene` |

### In `innertube`

| Files | Contents |
| --- | --- |
| `request`, `visitor`, `profile` | Sending a request, signed in or not |
| `watch`, `tracking`, `edits` | The radio after a song, play reports, changes to the library |
| `home`, `search`, `album`, `library`, … | One file for each kind of page |
| `json`, `items`, `shelves`, `item_models`, `labels` | Reading the answers. `items` is the only reader for tracks, albums, artists and playlists; no page has its own. |
| `player`, `player_requests`, `formats`, `probe`, `urls`, `url_cache`, `stream`, `ytdlp` | From a video ID to an audio URL that works |

### In `offline`

| Files | Contents |
| --- | --- |
| `proxy*`, `range*`, `refresh` | The local server that mpv reads from, and the ranges it asks YouTube for |
| `audio`, `track_files` | Audio on disk |
| `download*`, `covers` | Downloads and their covers |
| `library_db` | Play history and liked songs |

## Threads

The UI thread holds all state. It never waits for the network or the disk.

```mermaid
sequenceDiagram
    participant UI as UI thread
    participant L as Worker lanes
    participant P as Range proxy
    participant M as mpv
    UI->>L: Job (search, resolve, cover, download)
    L-->>UI: Msg
    UI->>M: load http://127.0.0.1/…
    M->>P: ranges
    P-->>M: audio, also written to the cache
    M-->>UI: position, end
```

| Lane | Work |
| --- | --- |
| Stream | Find and prepare audio URLs |
| Browse | Pages, search, sign-in |
| Art | Covers |
| Disk | Downloads and small writes |
| Presence | Discord |

Only the newest click and the newest search count. Older ones that still wait are skipped, and their late answers are dropped.

## Streams

YouTube Music has no public API. ytm sends InnerTube player requests:

| Session | Client | Formats | Notes |
| --- | --- | --- | --- |
| Signed in | `WEB_REMIX` with cookies | Opus, about 256 kbps with Premium | URLs always have challenges |
| Signed out | `VISIONOS` | Opus, about 130 kbps | Some connections get a bot check; ytm retries on a new one |

Challenges: `n` (a wrong value slows the download) and `sig` (a missing value fails). The answers come from two functions in YouTube's player script, about 3 MB, which changes about once a week.

```mermaid
sequenceDiagram
    participant S as innertube
    participant C as players/ cache
    participant J as QuickJS (in ytm)
    participant A as Player API
    S->>S: player version (every 30 min)
    alt new version
        S->>J: prepare(player script), 4 s or more
        J-->>C: its two functions
    end
    S->>J: load, 0.3 s
    S->>A: player request
    A-->>S: formats
    S->>J: solve n, sig
    J-->>S: 2 ms
```

- The solver is yt-dlp's [ejs](https://github.com/yt-dlp/ejs) (`js/ejs`), compiled into the program with QuickJS-ng.
- Player code runs in the ytm process, but gets no file, network or process functions. A deadline and a memory limit stop bad code.
- While ytm prepares a new version, tracks use the previous one. If there is no previous version, signed-in playback waits for preparation. It tries an anonymous stream only if the signed-in request fails.
- If the player API fails, ytm runs `yt-dlp` from its own folder or `PATH`. yt-dlp wants a JavaScript runtime of its own: `deno`, `node` or `bun` from `PATH`, or `qjs.exe` in the Windows zip.

The local proxy caches audio as mpv reads it. It cancels the current request when mpv disconnects. Only the opening range can have parallel requests if the response is slow. The proxy gets a new URL after a 403 and continues after an early end.

Order for a track: download, audio cache, URL cache, player API, yt-dlp. The next track and rows under the pointer resolve in advance. The proxy and both caches use a separate key for each quality setting and sign-in state.

## Sign-in

ytm opens a Chromium browser with a separate profile for sign-in. The profile retains Google sign-in data. Only YouTube cookies go into `cookies.txt`.

- The desktop app opens YouTube Music in that profile without a window once an hour. It verifies the new cookies with the account menu before it saves them.
- If a read request and its retry report a signed-out session, ytm checks the account menu. If that also reports a signed-out session, ytm tries browser renewal and retries the read once. A temporary browser or network error delays renewal for five minutes.
- One worker handles the profile and cookie file. Updates from earlier sessions are ignored. A late response can update only cookies that have not changed since the request.
- A browser session can hold several Google accounts. `account.json` says which one is active.
- Sign-out removes the cookies and everything that came with the session. Settings, library and downloads stay.

## Data

`platform/paths.blood` has the folders. Files are mode 600 and folders 700 on Linux.

The formats are those of v0.1.x, which was written in Rust. Keep them readable for it:

| File | Rule |
| --- | --- |
| `settings.json` | Members that this version does not know are kept. |
| `library.db` | Same schema, WAL mode. |
| `downloads/tracks/ID.json` | One record per audio file. v0.1.x deletes audio without one. |
| `downloads/collections.json`, `queue.json` | Collections and waiting downloads. |
| `cache/audio/ID-QUALITY.json` | Gain. `played_at` is ours; without it the file's time counts. |
| `cache/players/ID.js`, `ID.sts` | Prepared player code and its timestamp. |
| `rustypipe_cache.json` | Second copy of the v0.1.x session. Read for the active account; removed on sign-out and sign-in. |

## Updates

```mermaid
sequenceDiagram
    participant Y as ytm
    participant G as GitHub releases
    Y->>G: releases/latest
    G-->>Y: v0.3.0, archive, SHA256SUMS
    Y->>Y: download, check SHA-256
    alt Linux
        Y->>Y: replace the ytm file (rename)
    else Windows
        Y->>Y: rename files to NAME.old, add the new ones
    end
    Y->>Y: Restart: start the new version, end this one
    Y->>Y: new version deletes *.old
```

Older versions install newer releases with their own code, so these are fixed:

- Tags `v1.2.3`, assets `ytm-linux-x86_64.tar.gz`, `ytm-windows-x86_64.zip` and `SHA256SUMS`.
- Linux: only the file `ytm` is taken from the archive, so everything else must be in it or in system libraries. `tools/build.sh` checks this.
- Windows: the zip has no folders. Each file goes next to `ytm.exe`.

Releases are built for baseline x86-64. Blood's default needs AVX2.

## Platforms

| | Linux | Windows |
| --- | --- | --- |
| Window | Wayland or X11, Vulkan (wgpu) | Win32, Direct3D 12, DirectWrite |
| Titlebar | The desktop's; X11 on GNOME, which gives Wayland windows none | Drawn by ytm |
| libmpv | System library | `libmpv-2.dll`, loaded at run time |
| Media keys | MPRIS, `org.mpris.MediaPlayer2.ytm` | System Media Transport Controls |
| TLS | Blood's own, system roots | Same; updates use WinHTTP |
| Install | `~/.local/bin`, desktop entry | `%LOCALAPPDATA%\Programs\ytm`, Start menu, uninstall entry |

Paths use `/` in code on both systems. `ytm.platform.native_path` converts text that other programs read.

## pkg/ui

`vendor/ui` is Blood 0.0.19's UI package with our patches. [vendor/UPSTREAM.md](../vendor/UPSTREAM.md) lists them, with the reports for the Blood team.

Blood 0.0.19 limits to know about:

- A package that does not compile stops `blood check` and `blood test` for the whole workspace.
- HTTP requests cannot be cancelled. The client has HTTP/1.1 and IPv4 only, and its TLS code has had no audit.
- `tools/cc/clang` wraps the compiler, because Blood passes a flag that breaks pkg/ui on Linux.
