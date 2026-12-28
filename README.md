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

ytm keeps a separate browser profile for Google sign-in. While the desktop app runs, it opens YouTube Music in the background once an hour and when YouTube rejects a session. Sign out to delete the profile. If you signed in with v0.2.0 or imported cookies, sign out and use **Sign in** once to enable renewal.

### Updates

ytm looks for a new release at start and every 6 hours, checks it against `SHA256SUMS`, installs it and shows **Restart**. Turn this off in Settings, or run `ytm update`.

If the ytm folder is not writable, ytm only links to the release.

**From v0.1.x on Linux:** those versions cannot replace themselves. Install the new version by hand once. Your data stays.

### If playback breaks

Update ytm. If that does not help, install or update `yt-dlp`: ytm uses it when YouTube's player API fails. Settings > Open log shows the cause.

## Files

| Linux | Windows | Contents |
| --- | --- | --- |
| `~/.local/share/ytm/` | `%LOCALAPPDATA%\ytm\` | Your data (owner-only) |
| `… cookies.txt`, `account.json`, `sign-in-browser/` | | Session |
| `… settings.json` | | Settings |
| `… library.db` | | Play history and liked songs (SQLite) |
| `… downloads/` | | Downloaded tracks |
| `… ytm.log` | | Log |
| `~/.cache/ytm/` | `%LOCALAPPDATA%\ytm\cache\` | Played audio (2 GiB by default), covers, stream URLs, prepared players |

v0.1.x uses the same files, so you can go back to it.

## Build

```sh
tools/setup.sh test    # Ubuntu 24.04: installs Blood and the libraries
tools/build.sh         # out/ytm
```

More: [contributing](docs/contributing.md), [architecture](docs/architecture.md).

## License

GPL-3.0-only. See [LICENSE](LICENSE).
