# Performance

Measured on 23 Dec 2026 on Linux, built for x86-64-v3. Releases are built for baseline x86-64.

<!-- perf-begin -->
## Performance measurements (frames, profiles, startup, build flags)

Written by `bench/perf.py`. Frame harness: `bench/frames`; parse CLI: `bench/parse`. Frames rendered headless at 1120x740 Retina2x (2240x1480) with the app's fixture state.

Host load average at end of measurements: 2.69 / 5.80 / 6.47 (1/5/15 min; startup and wall times vary with shared host load).

### Frame times

Each case: 5 processes x 100 frames (steady = frames 1..100, 500 samples per case; first frame = frame 0, 5 samples). Steady idle frames skip `Window.present` like `Runner.present_slot`. p50/p99 are nearest-rank over the 500 steady samples; GPU submit is the Linux host's `GPU submit:` line per process (median of 5 runs; its p99/max includes the cold first submit).

| Steady frame case | kind(s) | p50 ms | p99 ms | max ms | step p50 ms | present p50 ms | heap allocs/frame (med/max) | nodes | host GPU p50 / p99 / max us |
|---|---|---|---|---|---|---|---|---|---|
| Warm unchanged (demo fixture) | idle=500 | 0.00 | 0.00 | 0.01 | 0.000 | 0.000 | 0 / 0 | 324 | 2108 / 2108 / 2108 (cold submit only; steady idle does not present) |
| Scroll step (home, Wheel +/-48 pt) | idle=5, paint=495 | 0.91 | 2.48 | 3.03 | 0.243 | 0.658 | 0 / 2 | 376 | 86 / 1730 / 1730 |
| Hover change (home, Move 390<->450) | paint=500 | 0.78 | 2.30 | 3.54 | 0.162 | 0.600 | 0 / 2 | 376 | 77 / 574 / 1936 |
| PlayerTick 15 Hz (demo; only progress bar changes) | rebuild:msg=500 | 0.92 | 2.15 | 3.01 | 0.267 | 0.630 | 22 / 116 | 324 | 76 / 278 / 1461 |
| Search 200 rows, unchanged after first frame | idle=500 | 0.00 | 0.00 | 0.00 | 0.000 | 0.000 | 0 / 0 | 333 | 1402 / 1402 / 1402 (cold submit only; steady idle does not present) |
| Forced full rebuild (demo, invalidate each frame) | rebuild:msg=500 | 0.90 | 1.90 | 2.82 | 0.253 | 0.628 | 22 / 100 | 324 | 70 / 266 / 1395 |

| Cold first frame | p50 ms | p99/max ms | step p50 ms | present p50 ms | heap allocs | nodes | host GPU submit (5-run median p50 / max us) |
|---|---|---|---|---|---|---|---|
| demo fixture | 18.57 | 24.37 | 4.57 | 13.83 | 1107 | 324 | 2108 / 2108 |
| home fixture | 22.87 | 24.62 | 5.81 | 16.87 | 904 | 376 | 86 / 1730 |
| search 200 rows | 13.08 | 13.41 | 3.59 | 9.68 | 1481 | 333 | 1402 / 1402 |

### Startup and idle RSS

| Measurement | Value | Notes |
|---|---|---|
| Exec -> first presented frame (`bench.frames --case startup`) | 269.17 ms p50 (min 260.92, max 602.29, n=7) | Same Window.open/fonts/fixtures/step/present path as `ytm --snap`; CLOCK_MONOTONIC timestamp right after first `Window.present`, minus Python clock just before Popen. Sandbox HOME/XDG reused across runs; first cold run 602.29 ms (fontconfig/Vulkan cache). |
| `out/ytm --snap --scene demo --size 1120x740` | 532.08 ms p50 wall; 350.7 MiB peak RSS | Exec -> exit, includes PNG screenshot write. Runs: 720.5, 532.1, 560.5, 512.4, 399.7 ms; first cold run 720.48 ms. |
| Headless `ui.app.Runner` idle 5 s (`bench.frames --case runner-idle`) | RSS median 208.2 MiB, max 208.2 MiB | runner-idle seconds=5 turns=46 elapsed_ms=5090; sampled VmRSS 23 times; rc=0 |

### JSON parse of the 236 KiB search response

`bench.parse --iterations 10` on `innertube/fixtures/search.json` (the real 236 KiB search response; `ytm.innertube.parse_search_response` is the same code the `itcli search` dev CLI calls after fetch).

- Response size: 241,680 bytes
- Parse time: 0.17 ms p50 (min 0.17, max 0.25)
- Heap allocs: 735 per parse

### `blood profile`

CPU sampling (`--sample`) is unavailable here: `perf` is not installed and `libprof.so` is absent. The profile reports static code-size/trap findings and PMU counters; top runtime hotspots are obtained with PGO execution counts (`blood build ... --pgo generate=DIR`, one run, `llvm-profdata merge`, `blood profile --profdata`) — counts, not CPU time.

#### App snapshot (`blood profile ytm.main -- --snap ... --scene demo --size 1120x740`)

~~~
profile ytm.main  cpu=intel-f6m141  mode=hybrid  def=b1b40451  std=default (ok)
run (med of 6 +1w): wall 437.21ms  rss 350.3MiB  text 9.1MiB  stripped 10.8MiB  load 6.38/16
pmu: insns 1.428B  cycles 740.02M  ipc 1.93  br-miss 3.55M  l1d 58.54M  dtlb 109.0K  llc 403.5K
stalls & mem: fe n/a  be n/a  stlf 419.1K  allocs 1.4K  buf-copies 181  regime=MIXED

  28685B  vec=32B  frame=4096B  spills=1064  traps=133 avx2=153  bsqlite.eval_partition
  12984B  vec=32B  frame=3232B  spills=315  traps=64 avx2=397  image.vert_row_dispatch
  11447B  vec=32B  frame=4096B  spills=581  traps=57 avx2=212  image.jpeg.decode_scan
  10495B  vec=16B  frame=584B  spills=294  traps=57  ui.engine.grow_w
  17203B  vec=32B  frame=2744B  spills=761  traps=54 avx2=91  bsqlite.finish_groups

 1. LoopTrap bsqlite.eval_partition (.blood/pkgs/4f8d49e138781d56a61c6bc8e8cb867a8845fe0a57c2ec169cd82258ec859717/query/window/eval.blood) count=133: __blood_trap_integer_overflow (bir_checked=84)
    fix: slice src[start..end] once before loop or add requires bound
 2. LoopTrap image.vert_row_dispatch (.blood/pkgs/8bbd11cf72a1f4dae27dc1684b514d5a66e6db7beefcf4b3d622576faa857f55/resample/vertical.blood) count=64: __blood_trap_bounds_check (bir_checked=4)
    fix: slice src[start..end] once before loop or add requires bound
 3. LoopTrap image.jpeg.decode_scan (.blood/pkgs/8bbd11cf72a1f4dae27dc1684b514d5a66e6db7beefcf4b3d622576faa857f55/jpeg/entropy/scans.blood) count=57: __blood_trap_integer_overflow (bir_checked=21)
    fix: slice src[start..end] once before loop or add requires bound
 4. LoopTrap ui.engine.grow_w (vendor/ui/slab/layout.blood) count=57: __blood_trap_bounds (bir_checked=15)
    fix: slice src[start..end] once before loop or add requires bound
~~~

#### Parse CLI (`blood profile bench.parse.main -- --iterations 30`)

~~~
profile bench.parse.main  cpu=intel-f6m141  mode=hybrid  def=e4d7d925  std=default (ok)  ck=0xa98df7df61a5d21a
run (med of 6 +1w): wall 5.44ms  rss 2.4MiB  text 274.9KiB  stripped 317.5KiB  load 6.48/16
pmu: insns 62.97M  cycles 20.43M  ipc 3.08  br-miss 31.9K  l1d 395.8K  dtlb 381  llc 939
stalls & mem: fe n/a  be n/a  stlf 43.1K  allocs 22.1K  buf-copies 390  regime=COMPUTE_BOUND

  3241B  vec=16B  frame=376B  spills=126  traps=16  std.map_case_utf8
  2262B  vec=32B  frame=312B  spills=58  traps=13 avx2=1  std.bytes.Bytes.push_scalar
  2430B  vec=32B  frame=120B  spills=58  traps=10 avx2=37  std.bytes.find
  1225B  vec=1B  frame=0B  spills=1  traps=10  std.rt.rt_lossy_decode
  636B  vec=1B  frame=0B  spills=0  traps=10  std.rt.ffi_cstr_retire_slot

 1. LoopTrap .text.unlikely..L__blood_trap_common count=24: surviving trap/bounds_check call in machine code (24)
    fix: slice src[start..end] once before loop or add requires bound
 2. LoopTrap std.map_case_utf8 (std/text/case.blood) count=16: __blood_trap_bounds_check (bir_checked=12)
    fix: slice src[start..end] once before loop or add requires bound
 3. LoopTrap std.rt.arena_grow (std/rt/arena.blood) count=16: surviving trap/bounds_check call in machine code (16)
    fix: slice src[start..end] once before loop or add requires bound
 4. LoopTrap std.bytes.Bytes.push_scalar (std/bytes.blood) count=13: __blood_trap_bounds (bir_checked=0)
    fix: slice src[start..end] once before loop or add requires bound
~~~

#### App snapshot PGO execution counts (top 15)

~~~
  1. 100.0%  31.4K [31372]  std.Ord_for_f64 (std/num.blood)
  2. 38.2%  12.0K [11979]  std.rt.pool_env_limit (std/rt/buf.blood)
  3. 37.3%  11.7K [11699]  std.rt.pool_env_scan_byte (std/rt/buf.blood)
  4. 35.9%  11.2K [11247]  std.hash.fnv1a_from (std/hash_fast.blood)
  5. 35.2%  11.0K [11040]  ui.engine.HostMemo.record (vendor/ui/host/layout.blood)
  6. 34.3%  10.8K [10752]  ui.canvas.Ctx.new (vendor/ui/canvas.blood)
  7. 25.2%  7.9K [7894]  ui.engine.LayerBand.place (vendor/ui/gpu/encode.blood)
  8. 16.4%  5.1K [5146]  ui.Color.from_rgb (vendor/ui/gpu/abi.blood)
  9. 11.4%  3.6K [3588]  std.decode_char_lossy_to (std/text/utf8.blood)
  10. 11.2%  3.5K [3521]  ui.engine.host_fallback_width (vendor/ui/host/text.blood)
  11. 9.8%  3.1K [3084]  ui.svg.parse_svg_body (vendor/ui/svg_icon.blood)
  12. 9.8%  3.1K [3070]  ui.engine.IdIndex.new (vendor/ui/slab/motion.blood)
  13. 9.8%  3.1K [3069]  ui.engine.reserve_id_index (vendor/ui/window/reserve.blood)
  14. 8.5%  2.7K [2669]  std.rt.str_copy_to (std/rt/str.blood)
  15. 8.1%  2.6K [2553]  ui.engine.is_draggable_node (vendor/ui/view.blood)
~~~

#### Parse PGO execution counts (top 15)

~~~
  1. 100.0%  340.1K [340150]  std.skip_value_ok_with (std/json/parse.blood)
  2. 51.5%  175.1K [175111]  drop<Str>
  3. 46.7%  158.9K [158950]  std.pull_stop_mask (std/json/cursor.blood)
  4. 46.0%  156.5K [156500]  std.stop_at_slow (std/json/parse.blood)
  5. 35.8%  121.7K [121700]  std.json_raw_key_eq_escaped (std/json/cursor.blood)
  6. 22.4%  76.2K [76150]  std.json.Pull.next_key_start (std/json/cursor.blood)
  7. 22.4%  76.2K [76150]  std.json.Pull.after_key (std/json/cursor.blood)
  8. 17.0%  58.0K [57950]  std.json_raw_key_eq_long (std/json/cursor.blood)
  9. 11.4%  38.8K [38800]  std.find_pair_slice (std/bytes/ops.blood)
  10. 10.3%  35.0K [35050]  std.json.Pull.after_value (std/json/cursor.blood)
  11. 10.0%  34.1K [34100]  std.pull_str_stop (std/json/cursor.blood)
  12. 9.6%  32.6K [32650]  std.json.Pull.set_level (std/json/cursor.blood)
  13. 8.7%  29.6K [29600]  std.pull_key_start (std/json/cursor.blood)
  14. 8.7%  29.6K [29600]  std.pull_skip_ws_colon (std/json/cursor.blood)
  15. 8.4%  28.5K [28500]  drop<SpEndpoint>
~~~

### Release build flags

Each variant: `blood build app <flags>` (size of ytm binary) and `blood build bench/frames <flags>` (same app code; frame times: tick/hover 3 runs x 60 steady frames, search200 cold 5 runs). Default = `blood build` with no flags.

| Variant | Flags | `ytm` size | `frames` size | tick p50 / p99 ms | hover p50 / p99 ms | search200 cold p50 ms (step ms) |
|---|---|---|---|---|---|---|
| default | (default) | 11.28 MB | 2.38 MB | 0.84 / 1.86 | 0.69 / 1.55 | 12.14 (3.25) |
| release | --release | 11.28 MB | 2.38 MB | 0.85 / 1.83 | 0.74 / 1.82 | 13.11 (3.17) |
| opt3 | --opt 3 | 11.28 MB | 2.38 MB | 0.94 / 1.95 | 0.82 / 1.79 | 13.02 (3.85) |
| opt-s | --opt s | 9.89 MB | 2.03 MB | 0.82 / 1.41 | 0.80 / 0.94 | 12.76 (3.11) |
| lto-thin | --lto thin | 12.23 MB | 2.45 MB | 0.89 / 1.52 | 0.70 / 1.08 | 13.46 (3.38) |
| lto-full | --lto full | 12.03 MB | 2.36 MB | 0.83 / 1.29 | 0.69 / 0.89 | 11.30 (2.85) |

### Ranked performance findings

1. **PlayerTick 15 Hz: full rebuild, and all 22 heap allocs are memo replay of captured messages.** `PlayerTick` steady frames are `rebuild:msg` with p50 0.92 ms / p99 2.15 ms (step p50 0.267 ms, present p50 0.630 ms), 22 heap allocs/frame, 324 nodes; an unchanged frame is 0.000 ms with 0 allocs, and forced `invalidate` is the same rebuild (p50 0.90 ms, 22 allocs). Instrumented probe (`bench.frames --case tickprof` on a temporary probe copy): `on()` ~0.7 us and `Scene.invalidate()` ~0.1 us (0 allocs); draw ~40-60 us; engine step after draw ~150-180 us; present ~600-750 us. Memo replay at `vendor/ui/slab/memo.blood:645` (`msgs.append_cloned(entry.msgs)`) clones every captured message: 12 allocs in `memo-content`, 10 in `memo-right`, 0 in header/sidebar/player/progress; suppressing that single clone line drops tick allocs 22 -> 0. The captured messages carry `Track`/`Collection` (`app/view_search.blood:112,240,321,330,339,432,463,496`; `app/view_home.blood:72,79`; `app/view_queue.blood:123`), so each `Msg.clone()` deep-copies `Track.artist_links: Vec` and strings. App-side fix: `PlayTrackId { id }`, `OpenCollectionId { id }`, `OpenTrackMenuId { track_id }` with `find_track` / `open_collection_by_id` in `app/state.blood` (verified in probe: 22 -> 0 allocs, step allocs 0; clean A/B 5x100 frames: main p50 0.87 ms / p99 1.32 ms / 22 allocs vs app-fix 0.84 ms / p99 1.20 ms / 0 allocs, step p50 0.21-0.22 ms). pkg/ui-side: stop cloning captured messages during memo replay (store memo messages in a shared message table and replay indices, cloning only on click).
2. **Time is in pkg/ui step/encode and host present, not app draw or formatting.** Probe phase split per tick: layout 10-12 us, commit 30-34 us (`start_tracks` -> `IdIndex.fill` twice; PGO `ui.engine.IdIndex.fill` 64.7% of max block count), project 5 us, routing 2 us, a11y sync 17-18 us (PGO `a11y.build` 17.9%; Linux shell advertises no `CAP_A11Y`), `encode_gpu` 80-90 us (PGO `LayerBand.place` 100%, `clip_aabb`, `resolve_fill`), draw 40-60 us, rest ~20 us. Present ~0.6-0.75 ms: glyph shaping ~140-156 us (`vendor/ui/linux/wgpu_linux.c:966-972`, before the host's `t0`), GPU submit 54-71 us, and `wgpuDevicePoll(g->device, g->headless)` ~390-520 us (`wgpu_linux.c:1065`, headless forces `wait=true`). `format_duration`/paint_text/paint_rect themselves allocate 0 and take <3 us (`app/view.blood:674-768`). Concrete pkg/ui diffs: skip `a11y.sync` when backend has no `CAP_A11Y` (saves ~17 us), skip `start_tracks` when ids/layout/styles unchanged (~5-7 us), pass `false` to `wgpuDevicePoll` in frame present (readback/screenshot already force-waits at `1338/1342/1435`; saves ~0.4 ms headless), cache shaped glyph runs (~0.14 ms). Step p50 is under the 0.3 ms target once message payloads are fixed (probe with app fix + `wgpuDevicePoll(..., false)`: tick p50 0.36 ms / p99 0.70 ms, step p50 0.18 ms, present p50 0.18 ms, 0 allocs, PNG output unchanged); full frame <0.3 ms needs the host poll/shape changes (caching shaping alone is ~0.14 ms).
3. **236 KiB search response parse (streaming).** Streaming parse (`ytm.innertube.parse_search_response`, `innertube/parse.blood`) takes 0.17 ms p50 and 735 heap allocs per parse (file `innertube/fixtures/search.json`, 241,680 bytes), down from the previous DOM parse's 0.81 ms / 12,975 allocs. Remaining PGO block counts: `std.skip_value_ok_with` 100%, `drop<Str>` 51.5%, `std.pull_stop_mask` 46.7%, `stop_at_slow` 46.0%, `json_raw_key_eq_escaped` 35.8%, `Pull.next_key_start/after_key` 22.4% each, `json_raw_key_eq_long` 17.0%; profile PMU 62.97M insns over 30 iterations (~2.1M/parse), IPC 3.08, regime COMPUTE_BOUND. Remaining cost is in std.json cursor scanning/key compares, not DOM allocs; e.g. intern repeated key compares or specialize field lookup.
4. **Search 200 rows / steady paint frames.** Cold 200-row search frame: p50 13.08 ms (step 3.59 ms, present 9.68 ms), 1481 heap allocs, 333 nodes vs 324 nodes / 1107 allocs for demo; steady search200 idle frames are 0 allocs. Hover/scroll steady paint p50 0.78/0.91 ms (present 0.60/0.66 ms vs host GPU submit p50 77/86 us).
5. **Startup/snapshot and idle memory are dominated by GPU/shell setup, not app code.** Exec -> first frame is 269.17 ms, `ytm --snap` total 532.08 ms, and a headless idle Runner loop uses 208.2 MiB median RSS. Cold app step is 4.57 ms (search200 3.59 ms) while cold present is 13.83 ms; host first GPU submit alone is 2108 us.
<!-- perf-end -->
