# Latency

Time from a click or a track's end to the first audio, and to the last cover of a page. Real service, signed out, no audio device. Measured 23 Dec 2026.

## Run

```sh
export HOME=$(mktemp -d) XDG_DATA_HOME=$HOME/data XDG_CACHE_HOME=$HOME/cache   # never the real folders
export YTM_TRACE=$HOME/trace.log                                                # one line per job and resolve
./out/ytm --bench switch --ids ID,ID,ID --dwell 4000              # first click, next, replay
./out/ytm --bench advance --ids ID,ID --count 3 [--crossfade 5]   # natural track end; a larger count runs into the radio
./out/ytm --bench art [--query TEXT | --open-collection ID]       # first and last cover, placeholders left
```

`YTM_TRACE` also works in the normal app.

## Results (ms)

| | Linux before | Linux after | VM before | VM after |
|---|---|---|---|---|
| First click, new profile | 2557 | 172–1391 | 6940 | 745–936 |
| Next track | 1263–1941 | 50–57 | 1156–2325 | 151–383 |
| Replay | 50 | 50–55 | not measured | 215–337 |
| Track end to next track | 641–2254 | 51–56 | 1753–3013 | 159–214 |
| Track end to radio | 3750 | 51–58 | 3814 | 156–176 |
| Crossfade: next track audible | 547–624 | 3–5 | 381–818 | 141–197 |
| Home: page to last cover | 598 (12 of 20) | 119–207 (all) | 1094 (8 of 20) | 911–1801 (all) |
| Mix: page to last cover | 810 (16 of 41) | 149–178 (all) | 1176 (17 of 41) | 659–1154 (all) |

- "VM" is a Windows 11 VM with 4 cores, a software GPU and other work running. Its frames block the player poll, so its numbers are upper limits.
- A first click still depends on Google's audio server: a cold first range took 0.1 to 1.8 s.
- Rust v0.1.2 (`cargo run --example play_latency`), Linux: resolve 51–150, then first audio 50–654; prefetched 50–63, one of 1 s.

## What to keep

- **Bot check:** it depends on the connection, not the visitor ID. About one in four new connections to the player API gets it for most tracks; the others never do. A retry must dial again (`connection: close`).
- **mpv:** a property read right after a track ends blocks for 0.4 s. The shim keeps the last position and duration instead.
- **Memoized pages:** an uploaded cover needs a new `ui_rev`, or the page keeps its placeholder.
- **Proxy:** it must serve several connections. mpv opens a second one while the first is still being checked.
