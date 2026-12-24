# Performance

How ytm draws, starts and parses, headless on Linux at 1120x740 points and 2x scale, built for baseline x86-64 as releases are. `bench/perf.py` writes the tables. Time to the first audio is in [latency.md](latency.md).

<!-- perf-begin -->
Measured on 24 Dec 2026, load average 15.7.

## Frames

| Frame | p50 ms | p99 ms | Layout and draw p50 ms | Present p50 ms | Heap allocations | Nodes |
| --- | --- | --- | --- | --- | --- | --- |
| Nothing changed | 0.00 | 0.00 | 0.00 | 0.00 | 0 | 330 |
| Scroll step on home | 0.63 | 1.48 | 0.44 | 0.18 | 0 | 394 |
| Hover change on home | 0.45 | 1.63 | 0.30 | 0.15 | 0 | 394 |
| Player tick: only the progress bar moves | 0.55 | 1.20 | 0.42 | 0.13 | 0 | 330 |
| Search with 200 rows, nothing changed | 0.00 | 0.00 | 0.00 | 0.00 | 0 | 331 |
| Forced full rebuild | 0.64 | 1.11 | 0.50 | 0.14 | 0 | 330 |

| First frame | p50 ms | Layout and draw p50 ms | Present p50 ms | Heap allocations |
| --- | --- | --- | --- | --- |
| Playing | 18.3 | 5.3 | 13.0 | 981 |
| Home | 26.0 | 9.0 | 17.9 | 956 |
| Search with 200 rows | 15.1 | 4.9 | 10.7 | 1058 |

## Startup, memory, parsing

| | |
| --- | --- |
| Start to first frame | 612 ms |
| Memory of an idle window | 204 MiB |
| Parse a search response of 236 KiB | 0.23 ms, 739 heap allocations |
<!-- perf-end -->

## What the numbers mean

- An unchanged frame costs nothing: the window is not drawn again.
- The player tick redraws 15 times a second while music plays, so it is the frame to keep cheap.
- Start-up time and idle memory are mostly Vulkan and fonts, not ytm.
- Blood's optimization flags changed the size (9.9 to 12.2 MB) and not the frame times on 23 Dec 2026, so releases use none. `bench/perf.py --flags` compares them again.