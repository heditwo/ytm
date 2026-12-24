# Architecture

## Packages

```mermaid
flowchart LR
    app["app: state, navigation, workers"] --> views & theme & innertube & offline & system & player & mpris
    views["views/*: settings, library, artist, explore, lyrics, downloads, menus"] --> theme
    theme["theme: palette, fonts, icons"] --> ui
    app --> ui["vendor/ui: pkg/ui with our patches"]
    innertube["innertube: catalog, library, edits, streams"] --> auth & js
    js["js: QuickJS and the challenge solver"]
    offline["offline: range proxy, audio cache, downloads, library.db"] --> innertube
    system["system: commands, updates, install, Discord"] --> auth
    auth["auth: cookies, account, sign-in, settings, paths"]
    player["player: libmpv, crossfade"]
    mpris["mpris: D-Bus and Windows media controls"]
```

All packages use `model` (plain data and the version). C code is only in shims next to the package that needs it, and in `js/quickjs`.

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

There are lanes for streams, pages, covers and downloads. A result has a sequence number, so an old one is dropped after a newer click.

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
- While ytm prepares a new version, tracks use the previous one. With none, a signed-in user gets a signed-out stream.
- If the player API fails, ytm runs `yt-dlp` from its own folder or `PATH`. yt-dlp wants a JavaScript runtime of its own: `deno`, `node` or `bun` from `PATH`, or `qjs.exe` in the Windows zip.

A stream goes through a local proxy, which asks for ranges twice when the first answer is slow, gets a new URL after a 403, and continues after an early end.

Order for a track: download, audio cache, URL cache, player API, yt-dlp. The next track and rows under the pointer resolve in advance.

## Sign-in

Google blocks sign-in in embedded views, so ytm opens a real browser with a private profile, reads its cookies after sign-in, and deletes the profile. Only youtube.com cookies are kept.

- `Set-Cookie` headers from YouTube update `cookies.txt`, which keeps the session alive.
- A browser session can hold several Google accounts. `account.json` says which one is active.
- Sign-out removes the cookies and everything that came with the session. Settings, library and downloads stay.

## Data

Paths are in `auth/store.blood`. Files are mode 600 and folders 700 on Linux.

The formats are those of v0.1.x, which was written in Rust. Keep them readable for it:

| File | Rule |
| --- | --- |
| `settings.json` | Members that this version does not know are kept. |
| `library.db` | Same schema, WAL mode. |
| `downloads/tracks/ID.json` | One record per audio file. v0.1.x deletes audio without one. |
| `downloads/collections.json`, `queue.json` | Collections and waiting downloads. |
| `cache/audio/ID.json` | Gain. `played_at` is ours; without it the file's time counts. |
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
- Linux: only the file `ytm` is taken from the archive, so everything else must be in it or in system libraries. `tools/build-linux.sh` checks this.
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

Paths use `/` in code on both systems. `ytm.auth.native_path` converts text that other programs read.

## pkg/ui

`vendor/ui` is Blood 0.0.19's UI package with the patches in `vendor/patches`: text and image fixes, pointer events, scrolling, the Windows titlebar and faster frames. Issue drafts for the Blood team are in [vendor/upstream-qa/REPORT.md](../vendor/upstream-qa/REPORT.md).

Blood 0.0.19 limits to know about:

- A package that does not compile stops `blood check` and `blood test` for the whole workspace.
- HTTP requests cannot be cancelled. The client has HTTP/1.1 and IPv4 only, and its TLS code has had no audit.
- `tools/cc/clang` wraps the compiler, because Blood passes a flag that breaks pkg/ui on Linux.