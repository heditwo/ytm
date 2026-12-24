# ytm in Blood

A rewrite of ytm in [Blood](https://blood-lang.org) 0.0.19 (pre-alpha). It lives next to the Rust app (`crates/`), which stays the reference. Runs on Linux and Windows.

![Live search](docs/blood-live-search.png)

Screens: [home](docs/blood-live-home.png), [album](docs/blood-live-album.png), [explore](docs/blood-explore.png), [artist](docs/blood-artist.png), [library](docs/blood-library-page.png), [settings](docs/blood-settings.png), [lyrics](docs/blood-lyrics.png), [downloads](docs/blood-downloads.png), [menu](docs/blood-menu.png). Rust references: `docs/ref/`.

## Build and run

Needs: Blood toolchain, clang 19+ (`#embed`), libmpv, libdbus, Wayland/X11 + FreeType/HarfBuzz/Fontconfig, wgpu-native v29, deno or node (YouTube challenge solver), yt-dlp (fallback only).

```sh
curl -fsSLO https://github.com/anomalyco/blood/raw/HEAD/tools/install/install.sh && sh install.sh
mkdir -p ~/.local/opt/wgpu-native && cd ~/.local/opt/wgpu-native \
  && curl -fsSLO https://github.com/gfx-rs/wgpu-native/releases/download/v29.0.1.1/wgpu-linux-x86_64-release.zip \
  && unzip wgpu-linux-x86_64-release.zip

cd blood
. tools/env.sh
(cd app && blood build -o ../out/ytm)
./out/ytm                                   # window
./out/ytm login cookies.txt | logout | update | install | uninstall [--purge]
./out/ytm --snap out.png --scene demo --size 1120x740                  # headless, fixtures (all Rust scene names)
./out/ytm --live --snap out.png --size 1120x740 --query "daft punk"   # headless, real data
./out/ytm --smoke-play KzLlVKXKnyU          # headless playback check (ao=null, volume 0)
./out/ytm --bench switch|advance|art       # headless latency check, see bench/latency.md
```

Data: `~/.local/share/ytm-blood/` (files 0600, dirs 0700). Reads `~/.local/share/ytm/cookies.txt` and imports a copy of the Rust `library.db` once; never writes there.

Log: `ytm.log` in the data folder (`%LOCALAPPDATA%\ytm-blood\ytm.log` on Windows). It has each startup step (cookies, account, home page) and the details of each failure. Cookie values and URL queries are hidden. Above 2 MB it becomes `ytm.log.1` at the next start.

## Layout

```mermaid
flowchart LR
    app["app: state, navigation, worker lanes"] --> views & theme & innertube & offline & system & player & mpris
    views["views/*: settings, library, artist, explore, lyrics, downloads, menus"] --> theme
    theme["theme: palette, fonts, SVG icons"] --> ui
    app --> ui["vendor/ui: pkg/ui + our patches"]
    innertube["innertube: catalog, library, edits, streams"] --> auth
    offline["offline: range proxy, audio cache, downloads, library.db"] --> innertube
    system["system: CLI, Discord, update, install"] --> auth
    auth["auth: cookies, keep-alive, browser sign-in, settings"]
    player["player: libmpv shim, crossfade"]
    mpris["mpris: libdbus / SMTC shims"]
```

## What works

- All Rust screens: home, explore, genre, search (+ suggestions, filters), album/playlist, artist, library (all sections), liked, recently played, downloads, settings, lyrics (synced), queue, player bar, track menu (right-click, `…`), seek tooltip, update and offline banners.
- Playback: libmpv through a local range proxy (hedged ranges, re-resolve on 403/range-limit, resume on early EOF, background URL check), audio disk cache, downloads, crossfade, gapless, normalization, quality setting, radio autoplay.
- Streams: VISIONOS/WEB_REMIX player requests, ejs `n`/`sig` solver in one long-lived no-permission `deno` process (Node permission model or QuickJS fallback), yt-dlp fallback. The next track, the radio after the last track and hovered rows resolve in the background. See [bench/latency.md](bench/latency.md).
- Artwork: every cover of the page, queue and sidebar, most visible first; eight parallel downloads on kept connections; disk cache in `art` below the cache folder (200 MiB).
- Account: browser sign-in via Chromium DevTools, cookies.txt import, session keep-alive (Set-Cookie merge, v0.1.2 expiry rule, no cookie rotation), signed-in home/search/library/liked/history. Library edits are built but only tested against fakes.
- MPRIS (`org.mpris.MediaPlayer2.ytm_blood`), Discord presence (clears 10 s after a pause, as in Rust), update check/install, desktop install, settings parity.
- 882 tests, all passing (and 390 in `vendor/ui`): playback on generated sine audio, MPRIS on a private bus, sign-in in headless Chromium, proxy against a fake upstream.

## What doesn't

- Not verified with a person: audible sound, a real GPU and mixed-DPI monitors, real Google sign-in, real Discord, installing a real update. Linux was tested headless; Windows in a Windows 11 VM.
- Small gaps: `…` menus in artist/library open at a fixed spot, suggestions dropdown not anchored with the new popover API.

## Verdict

| | Rust ytm v0.1.2 | Blood rewrite |
|---|---|---|
| Features | full | near parity on Linux and Windows; see gaps |
| Code | 33.3k lines (tests incl.) | 36.0k + 8.9k tests + 1.7k C; JSON parsing done by hand (Rust uses rustypipe) |
| Binary | 75 MB (64 MB stripped) | 11.3 MB (9.9 MB with `--opt s`) |
| First frame | ~206 ms (GPU init + frame) | ~270 ms |
| Headless snapshot RSS | 345 MiB | 351 MiB |
| Player tick (15 Hz) | — | 0.25 ms p50, 0 allocs |
| Hover redraw | — | 0.18 ms p50, 0 allocs |
| 200-row search, cold | — | 10.7 ms (virtualized) |
| Search JSON parse (236 KB) | — | 0.17 ms |
| Stream resolve | 0.12–0.18 s | 0.1–0.3 s; ~1.2 s first ever (solver) |
| Windows | yes | yes, tested in a Windows 11 VM only |

Numbers: [bench/results.md](bench/results.md) (`bench/run.sh`). Rust build times there are unreliable (host was swapping).

### Windows

- Build from Linux: `tools/build-windows.sh` writes `out/ytm-blood-windows-x86_64.zip` and `out/SHA256SUMS`. It uses the Windows SDK that `cargo xwin` downloaded.
- TLS: Windows installs most roots on first use, so `system/win_roots.c` asks for the Google roots before the first connection.
- Data: `%LOCALAPPDATA%\ytm-blood`, cache in `cache` below it. In code, paths use `/` on every OS; `ytm.auth.native_path` converts text that other programs read.
- Next to `ytm.exe`: `libmpv-2.dll`, `yt-dlp.exe`, `qjs.exe`, `yt.solver.lib.min.js`, `yt.solver.core.min.js`. `ytm install` needs all of them.
- mpv: `player/mpv_shim.c` loads the DLL at run time. The UI loop cannot wait on file descriptors, so the app polls mpv and the media keys on its 30 ms timer.
- Media keys: `mpris/smtc_shim.c` (System Media Transport Controls), same C functions as the D-Bus shim.
- `system/win_shim.c`: Start menu shortcut, uninstall registry entry, Discord named pipe.
- Challenge solver: `deno` or `node` from `PATH`, else `qjs.exe`, which has no permission sandbox. `qjs.exe` needs 5 to 40 s per YouTube player version. The app prepares it at startup and every half hour; until it is ready, tracks use the previous version or a signed-out stream.

- Titlebar: the header is the titlebar, as in the Rust app. The window keeps native drag, double-click, resize edges and snap layouts. `app/live.blood` (`sync_titlebar`) tells the window which parts are controls. Linux keeps the desktop's own frame. GNOME gives Wayland windows no frame, so the app uses XWayland there.
- Side-by-side screenshots with the Rust app at 100%, 150% and 200%: `docs/windows/`. At 2560x1440 with the final build: `docs/windows-final/`.

### pkg/ui

32 patches in `vendor/patches/`:
- **Look:** built-in Inter and IBM Plex Mono (same files as Rune), smooth curves in icons, boxes on whole pixels at 125% and 150%, no gaps inside filled icons (Windows and Linux shaders only; the Metal library needs a Mac to rebuild).
- **Fixes:** SVG icons, rounded image clipping, static headless render.
- **New APIs:** group clicks, ellipsis, default font rebinding, runner image upload, 1024 image slots (was 256), horizontal scroll, hover events, right-click on Linux, anchored popovers, Linux horizontal wheel.
- **Windows (`win-*.patch`):** window icon, hover reset when the pointer leaves, right and middle buttons, no redraw of an unchanged frame, Skia-style DirectWrite text as in Rune, titlebar drawn by the app, window DPI sync.
- **Mouse wheel (`wheel-distance.patch`):** one notch scrolls as far as in the Rust app. Windows uses the "lines to scroll" setting.
- **Performance:** memo message ownership, a11y gating, motion skip, non-blocking present, glyph cache.

Upstream's own suite with all patches: 1276 passed / 6 failed. Unpatched gives 1277 / 5. The extra failure is upstream's test that forbids right-click on Windows, which `win-pointer-buttons.patch` updates; the harness skips test changes. Issue drafts and a cover note for the Blood team are in [vendor/upstream-qa/REPORT.md](vendor/upstream-qa/REPORT.md). Nothing filed.

Still worked around: a compiler wrapper (`tools/cc/clang`; Blood adds `-fno-gnu-inline-asm` to downloaded packages) and the vendored copy (downloaded packages can't include headers outside their folder).

### Blood gaps hit

- Workspace: one broken member blocks `check`/`test` for all.
- Closures: passing one to a generic helper from another package is refused.
- State: no module-level mutable state.
- Colours: alpha blends in linear space, so the palette uses pre-composited colours.
- Text: no line-height control. The built-in fonts use Rune's 1.25 em.
- Files: `std.sys` can't set file modes; the app calls `umask(077)` from a C shim.
- HTTP: client requests can't be cancelled mid-flight.
- Unaudited: TLS (pure Blood), HTTP/1.1 and IPv4 only.

### Bottom line

Blood carries the full app: HTTPS, JSON, threads, subprocess sandboxing, C libraries, SQLite, images and a GPU UI. Frame times hit the targets once pkg/ui was patched, and the binary is a sixth of Rust's. Risks: pre-alpha with no compatibility promise, unaudited TLS, and 32 pkg/ui patches we carry until upstream takes them.