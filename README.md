# ytm

A native YouTube Music client for Linux and Windows, written in [Blood](https://blood-lang.org).

![Search](docs/screenshots/search.png)

More: [home](docs/screenshots/home.png), [album](docs/screenshots/album.png), [explore](docs/screenshots/explore.png), [artist](docs/screenshots/artist.png), [library](docs/screenshots/library.png), [lyrics](docs/screenshots/lyrics.png), [downloads](docs/screenshots/downloads.png), [settings](docs/screenshots/settings.png).

- Home, search, Explore, library and artist pages.
- Liked songs, playlists, albums, podcasts and uploads.
- Offline downloads, synced lyrics, crossfade and sleep timer.
- Media keys and now-playing widgets while unfocused.
- Opus 256 kbps audio with Premium.
- Optional Discord status.

## Install

### Linux

Needs a Vulkan driver, `libmpv` (the `mpv` or `libmpv2` package), and a Chromium browser for sign-in.

Download `ytm-linux-x86_64.tar.gz` from the [latest release](https://github.com/heditwo/ytm/releases/latest), extract it and run `./ytm install`. This installs to `~/.local/bin` with a desktop entry and an icon.

### Windows

Download `ytm-windows-x86_64.zip` from the [latest release](https://github.com/heditwo/ytm/releases/latest), extract it and run `ytm.exe install`. This installs to `%LOCALAPPDATA%\Programs\ytm` with a Start menu entry. `ytm.exe` also runs without an install.

### Remove

`ytm uninstall` keeps your data. `ytm uninstall --purge` removes it too.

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

### Updates

ytm looks for a new release at start and every 6 hours, checks it against `SHA256SUMS`, installs it and shows **Restart**. Turn this off in Settings, or run `ytm update`.

If the ytm folder is not writable, ytm only links to the release.

**From v0.1.x on Linux:** those versions cannot replace themselves. Install the new version by hand once. Your data stays.

### If playback breaks

Update ytm. If that does not help, install or update `yt-dlp`: ytm uses it when YouTube's player API fails. Settings > Open log shows what happened. The log has no cookie values.

## Files

| Linux | Windows | Contents |
| --- | --- | --- |
| `~/.local/share/ytm/` | `%LOCALAPPDATA%\ytm\` | Your data (owner-only) |
| `… cookies.txt`, `account.json` | | Session |
| `… settings.json` | | Settings |
| `… library.db` | | Play history and liked songs (SQLite) |
| `… downloads/` | | Downloaded tracks |
| `… ytm.log` | | Log |
| `~/.cache/ytm/` | `%LOCALAPPDATA%\ytm\cache\` | Played audio (2 GiB by default), covers, stream URLs, prepared players |

v0.1.x uses the same files, so you can go back to it.

## Build

Needs Blood 0.0.19, clang 19+, lld, wgpu-native v29 and the development files of libmpv, D-Bus, Wayland, xkbcommon, XCB, FreeType, HarfBuzz and Fontconfig. `tools/ci-setup.sh test` installs all of this on Ubuntu 24.04.

```sh
tools/build-linux.sh      # out/ytm and out/ytm-linux-x86_64.tar.gz
tools/build-windows.sh    # out/ytm-windows-x86_64.zip, cross-compiled from Linux
tools/test.sh             # all tests; or: tools/test.sh auth -k cookies
scripts/install-linux.sh  # build and install
```

Before you run `blood` yourself: `. tools/env.sh`.

Runs without a window:

```sh
out/ytm --snap out.png --scene demo --size 1120x740          # fixtures
out/ytm --live --snap out.png --query "daft punk"            # real data
out/ytm --smoke-play KzLlVKXKnyU                             # playback, silent
out/ytm --bench switch                                       # see bench/latency.md
```

These use your data folder. Set `HOME` to a temporary folder for tests.

## Release

`scripts/release.sh 0.2.0` on `main` sets the version in `model/version.blood`, commits and pushes. CI tests, builds and publishes `v0.2.0`. Installed copies then update to it by themselves.

To take a release back, publish a higher version. Installed copies never go to a lower one.

See [docs/architecture.md](docs/architecture.md).

## License

GPL-3.0-only. See [LICENSE](LICENSE).