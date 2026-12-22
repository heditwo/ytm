# ytm

A native YouTube Music client for Linux and Windows.

- Home, search, Explore, library and artist pages.
- Liked songs, playlists, albums, podcasts and uploads.
- Offline downloads, synced lyrics, crossfade and sleep timer.
- Media keys and now-playing widgets while unfocused.
- Opus 256 kbps audio with Premium.
- Resumes your last phone track, paused.
- Optional Discord status.
- Tracks start in about 0.15 s.

## Install

### Linux

Needs `mpv` (`libmpv`), OpenSSL 3, a Chromium browser for sign-in, and one of Deno, Node, Bun or QuickJS (`qjs`) on `PATH`.

Download `ytm-linux-x86_64.tar.gz` from the [latest release](https://github.com/heditwo/ytm/releases/latest), extract and run `./ytm install`. Installs to `~/.local/bin` with a desktop entry and icons. `ytm uninstall` removes them; `--purge` also removes your data.

To build, install Rust 1.88+ and run `scripts/install-linux.sh`.

### Windows

Download `ytm-windows-x86_64.zip` from the [latest release](https://github.com/heditwo/ytm/releases/latest), extract and run `ytm.exe`. The zip includes `libmpv`, `yt-dlp` and QuickJS.

`ytm.exe install` copies ytm to `%LOCALAPPDATA%\Programs\ytm` and adds a Start menu entry. `ytm.exe uninstall` removes it; `--purge` also removes your data. Sign-in uses Microsoft Edge, Chrome or Brave.

### Playback

ytm uses YouTube's player API, with `yt-dlp` fallback. If playback breaks after a YouTube change, run `yt-dlp -U`.

## Use

| Key | Action |
| --- | --- |
| `/` | Go to search |
| `Space` | Play or pause |
| `n` / `p` | Next or previous track |
| `→` / `←` | Seek 10 s |
| `+` / `-` | Volume ±5 % |
| `m` | Mute or unmute |
| `Esc` / `Alt+←` | Back (clears search first) |
| `Ctrl+Q` | Quit |
| Media keys | Playback in any window |

### Sign in

Click **Sign in** and finish in the browser window. It closes after sign-in. From a terminal:

```sh
ytm login               # browser sign-in window
ytm login cookies.txt   # Netscape cookies.txt file, for machines without a browser
ytm logout
```

See [docs/architecture.md](docs/architecture.md#sign-in).

## Build

```sh
cargo build --release
cargo fmt --all
cargo clippy --workspace --all-targets
cargo test --workspace
```

Headless UI snapshot: `cargo run -- --snap target/demo.png --scene demo` (debug builds also accept `--tree`, `--script` and `--realtime`). Core probe without UI: `cargo run -p ytm-core --example probe -- "daft punk"`.

### Cross-compile for Windows

```sh
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin
scripts/package-windows.sh
```

Writes `dist/ytm-windows-x86_64.zip`. Needs `gh`, `bsdtar`, `llvm-readobj`, `llvm-dlltool` and `zip`, and downloads libmpv, yt-dlp and QuickJS.

For a native MSVC build, put `mpv.lib` and `libmpv-2.dll` in a folder, set `MPV_LIB_DIR`, run `cargo build --release`, then copy `libmpv-2.dll` next to `ytm.exe`.

## Releases

`scripts/release.sh 0.2.0` sets the version, commits and pushes. GitHub Actions builds both platforms and publishes `v<version>` when new. A manual run always builds and publishes only a new version.

## Updates

ytm checks for updates at start and every 6 hours, installs them after a `SHA256SUMS` check, and shows **Restart to update**. Turn it off in Settings.

Self-update needs a user-writable install (`~/.local/bin`, an extracted archive, or `%LOCALAPPDATA%\Programs\ytm`). Otherwise ytm links to the release.

## Files

| Linux | Windows | Contents |
| --- | --- | --- |
| `~/.local/share/ytm/library.db` | `%LOCALAPPDATA%\ytm\library.db` | Play history (SQLite) |
| `~/.local/share/ytm/cookies.txt`, `rustypipe_cache.json` | `%LOCALAPPDATA%\ytm\…` | Session (owner-only) |
| `~/.cache/ytm/players/` | `%LOCALAPPDATA%\ytm\cache\players\` | Prepared players (up to three) |
| `~/.local/share/ytm/sign-in-browser/` | `%LOCALAPPDATA%\ytm\sign-in-browser\` | Sign-in browser profile |
| `~/.cache/ytm/audio/` | `%LOCALAPPDATA%\ytm\cache\audio\` | Played tracks, up to 2 GiB |
| `~/.local/share/ytm/downloads/` | `%LOCALAPPDATA%\ytm\downloads\` | Downloaded tracks and covers |
| `~/.local/share/ytm/settings.json` | `%LOCALAPPDATA%\ytm\settings.json` | Settings |

## License

GPL-3.0-only. See [LICENSE](LICENSE).
