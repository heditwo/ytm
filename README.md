# ytm

A native YouTube Music client for Linux and Windows, written in Rust. It does not use Electron or a web view: [Rune](https://github.com/anomalyco/rune) draws the UI on the GPU and [mpv](https://mpv.io) plays the audio.

- Search, play a track, and get its radio in the queue, as in YouTube Music.
- Sign in to see your liked songs. With YouTube Music Premium, you get the 256 kbps Opus stream.
- Media keys work while another app has focus, through MPRIS on Linux and the System Media Transport Controls on Windows. ytm also shows in the desktop's now-playing widget.
- The app shows the window at once and does network and disk work off the UI thread. At rest it draws nothing.

## Install

### Linux

You need Rust 1.88 or later, `mpv` (for `libmpv.so`), a current `yt-dlp` on `PATH`, and Deno or Node, which yt-dlp uses for YouTube's JavaScript challenge. To sign in, you also need a Chromium-based browser: Chromium, Google Chrome, Brave, Microsoft Edge or Vivaldi.

```sh
cargo run --release
```

### Windows

Get `ytm-windows-x86_64.zip` (see [Build for Windows](#build-for-windows)), extract it to a folder and start `ytm.exe`. You install nothing else: the zip holds `ytm.exe`, `libmpv-2.dll`, `yt-dlp.exe` and `deno.exe`, and ytm uses them from its own folder.

Sign-in uses Microsoft Edge, which comes with Windows, or Chrome or Brave if one of them is installed.

### Both

YouTube changes often. When playback fails, update yt-dlp first (`yt-dlp -U`). Optional: `rustypipe-botguard` (`cargo install rustypipe-botguard`).

## Use

| Key | Action |
| --- | --- |
| `/` | Go to search |
| `Space` | Play or pause |
| `n` / `p` | Next or previous track |
| `→` / `←` | Seek 10 seconds forward or back |
| `Ctrl+Q` | Quit |
| Media keys | Play/pause, next, previous and stop, also while another app has focus |

### Sign in

Click **Sign in** in the app. A browser window opens on Google's sign-in page. When you finish, the window closes and your liked songs show. Sign-in works the same way on Linux and Windows. From a terminal:

```sh
ytm login               # the same sign-in window
ytm login cookies.txt   # for machines without a browser: a Netscape cookies.txt file
ytm logout
```

[docs/architecture.md](docs/architecture.md#sign-in) tells why sign-in works this way.

## Develop

```sh
cargo fmt --all
cargo clippy --workspace --all-targets
cargo test --workspace
cargo test -p ytm-core -- --ignored                       # also starts Chromium and uses the network
cargo run -p ytm-core --example probe -- "daft punk"      # search, stream and muted playback, no UI
cargo run -- --snap target/demo.png --scene demo          # render the UI headless with fixed data
cargo run -p ytm-core --example media_keys                # print what media keys send, no UI
```

Debug builds take Rune's headless flags: `--snap`, `--tree`, `--script`, `--realtime` and others. The `demo` and `library` scenes in `crates/ytm/src/app/scenes.rs` need no network.

| Path | Contents |
| --- | --- |
| `crates/ytm` | The app: `app/` holds the state and the actions that change it, `ui/` holds the views, `cli.rs` holds `login` and `logout` |
| `crates/ytm-core` | Everything that is not UI: catalog, streams, sign-in, playback and the play history |
| `docs/architecture.md` | How the parts fit, with diagrams |
| `scripts/package-windows.sh` | Cross-compiles and packages the Windows build |

### Build for Windows

Cross-compile from Linux:

```sh
rustup target add x86_64-pc-windows-msvc
cargo install cargo-xwin
scripts/package-windows.sh   # writes dist/ytm-windows-x86_64.zip
```

The script also needs `gh`, `bsdtar`, `llvm-readobj`, `llvm-dlltool` and `zip`. It downloads libmpv from [zhongfly/mpv-winbuild](https://github.com/zhongfly/mpv-winbuild), and yt-dlp and Deno from their releases.

To build natively on Windows with MSVC, put `mpv.lib` and `libmpv-2.dll` in a folder, set `MPV_LIB_DIR` to it, and run `cargo build --release`. Then copy `libmpv-2.dll` next to `ytm.exe`.

## Files

| Linux | Windows | Contents |
| --- | --- | --- |
| `~/.local/share/ytm/library.db` | `%LOCALAPPDATA%\ytm\library.db` | Play history (SQLite) |
| `~/.local/share/ytm/cookies.txt`, `rustypipe_cache.json` | `%LOCALAPPDATA%\ytm\…` | The session, readable only by you |
| `~/.local/share/ytm/sign-in-browser/` | `%LOCALAPPDATA%\ytm\sign-in-browser\` | The sign-in window's private browser profile |
| `~/.cache/ytm/thumbs/` | `%LOCALAPPDATA%\ytm\cache\thumbs\` | Album art |

## License

GPL-3.0-only, because rustypipe is GPL-3.0. See [LICENSE](LICENSE).
