# ytm

A native YouTube Music client for Linux, written in Rust. It does not use Electron or a web view: [Rune](https://github.com/anomalyco/rune) draws the UI on the GPU and [mpv](https://mpv.io) plays the audio.

- Search, play a track, and get its radio in the queue, as in YouTube Music.
- Sign in to see your liked songs. With YouTube Music Premium, you get the 256 kbps Opus stream.
- The app shows the window at once and does network and disk work off the UI thread. At rest it draws nothing.

## Requirements

- Linux with Wayland or X11
- Rust 1.88 or later
- `mpv`, for `libmpv.so`
- A current `yt-dlp` on `PATH`. YouTube changes often, so run `yt-dlp -U` when playback fails.
- To sign in: a Chromium-based browser, and `secret-tool` (libsecret) for `--from-browser`
- Optional: `rustypipe-botguard` (`cargo install rustypipe-botguard`)

## Use

```sh
cargo run --release
```

| Key | Action |
| --- | --- |
| `/` | Go to search |
| `Space` | Play or pause |
| `n` / `p` | Next or previous track |
| `→` / `←` | Seek 10 seconds forward or back |
| `Ctrl+Q` | Quit |

### Sign in

Click **Sign in** in the app. A Chromium window opens on Google's sign-in page. When you finish, the window closes and your liked songs show. From a terminal:

```sh
ytm login                         # the same sign-in window
ytm login --from-browser chromium # the session of a browser profile, read again at each start
ytm login cookies.txt             # a Netscape cookies.txt file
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
```

Debug builds take Rune's headless flags: `--snap`, `--tree`, `--script`, `--realtime` and others. The `demo` and `library` scenes in `crates/ytm/src/app/scenes.rs` need no network.

| Path | Contents |
| --- | --- |
| `crates/ytm` | The app: `app/` holds the state and the actions that change it, `ui/` holds the views, `cli.rs` holds `login` and `logout` |
| `crates/ytm-core` | Everything that is not UI: catalog, streams, sign-in, playback and the play history |
| `docs/architecture.md` | How the parts fit, with diagrams |

## Files

| Path | Contents |
| --- | --- |
| `~/.local/share/ytm/library.db` | Play history (SQLite) |
| `~/.local/share/ytm/cookies.txt`, `rustypipe_cache.json` | The session, readable only by you |
| `~/.local/share/ytm/sign-in-browser/` | The sign-in window's private browser profile |
| `~/.cache/ytm/thumbs/` | Album art |

## License

GPL-3.0-only, because rustypipe is GPL-3.0. See [LICENSE](LICENSE).
