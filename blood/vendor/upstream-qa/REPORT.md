# pkg/ui upstream QA — cover note

Prepared for the Anomaly/Blood team. Nothing has been filed upstream; issue drafts are local Markdown under `vendor/upstream-qa/issues/`.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1.

## Harness
```sh
cd blood
vendor/upstream-qa/run.sh /home/hedi/Work/worktrees/ytm/blood-rewrite/blood/vendor/patches
```
- Restores upstream `*_tests.blood` from pristine cache + required fixtures (`android/host` assets, `examples/smoke.blood`), lays packages out in upstream `pkg/ui...` paths from `vendor/upstream-qa/pristine/`, drops patch hunks that touch test files, applies source patches in order, runs `blood test --format=json` per test file with resume checkpoint.
- Final patches: 13 files in `vendor/patches/`, applied sequentially to pristine packages with **zero conflicts** (hash `4b8e2f14`).
- Upstream suite: 101 test files; baseline **1277 passed / 5 failed / 1 refused** (1282 tests; refused = `app/guide_tests` has no test declarations). Final patches: **1277 passed / 5 failed / 1 refused; no regressions**.
- Baseline failures are host/fixture-only and unchanged: `engine_layout_tests:114` (no Menlo font), `mac_shell_tests:734` (Linux `set_glass` assertion in macOS-only test), `round21_field_tests:165` (`ime_dirty` after `flush_offscreen`), `rounded_clip_tests` (missing repo-only `tools/ui-preview/build.sh`), `s_tier_layout_tests:75` (float boundary). Details/classification in `results.md`.

## Issue drafts (`issues/`)
All drafts reproduced: **yes** (15/15).

| Draft | Title | Reproduced |
|---|---|---|
| a | External package C sources get `-fno-gnu-inline-asm`, breaking pkg/ui Linux `.deplibs` inline asm | yes |
| b | External package C flags cannot include headers outside the package root | yes |
| c | BLOOD_CC wrapper must be named `clang`, or test links fail with TLS `__blood_heap_allocs` mismatch | yes |
| d | A syntax-broken workspace member blocks check/test of unrelated members | yes |
| e | `View.on_click` after a container attaches to its last descendant, not the container | yes |
| f | No Linux icon rendering: `IconRun`/`system_symbol` draws nothing | yes |
| g | Linux wgpu does not clip images to rounded corners | yes |
| h | `--headless-render` injects a scripted input sequence before saving the frame | yes |
| i | No ellipsis API on text/labels (`View.text_fit`/`label_fit` missing) | yes |
| j | Default font slots (`FACE_REGULAR`..`FACE_TABULAR_MONO`) cannot be rebound on Linux | yes |
| k | `ui.app.Runner` has no image upload/replace API | yes |
| l | Alpha compositing happens in linear sRGB, not encoded sRGB (translucent colors render too bright) | yes |
| m | No line-height control on `ui.Font` (fixed host metrics give 15 pt line box at 13 pt) | yes |
| n | No horizontal scroll container (vertical `View.scroll` only; wheel `dx` ignored) | yes |
| o | Closure literal passed to a generic helper whose callback parameter is a generic type is refused as "second-class closure" | yes |

## Patches (`vendor/patches/`)

| Patch | Size | What it fixes | Worker tests in patch | Perf (workers' reports) |
|---|---:|---|---|---|
| `0001-core-on-click-group.patch` | 9.9 KB | `View.on_click` after a closed container targets the closed group/open container, not the last descendant; child clicks preserved | 2 (`on_click_group_tests`) | 0 heap allocs on warm rebuilds |
| `0002-core-text-fit-ellipsis.patch` | 15.2 KB | Adds `View.label_fit`, `text_fit`, `text_box_fit`: UTF-8-safe truncation with trailing `…` via measure cache | 2 (`text_fit_tests`) | 0 heap allocs warm |
| `0003-core-font-rebind.patch` | 23.8 KB | Default/system face slots (`FACE_REGULAR`..) rebind via reserved `FACE_USER` remap across declaration, measurement, layout, encode | 3 (`font_rebind_tests`) | — |
| `0004-core-runner-replace-image.patch` | 2.7 KB | Adds `Runner.replace_image` / `Runner.upload_image`; invalidates on successful upload, safe on unopened window | 1 (`image_api_tests`) | — |
| `0005-core-scroll-axis.patch` | 66.7 KB | Horizontal/both-axis scroll (`scroll_x`, `scroll_both`), `dx`/Shift+wheel routing, host delta decode, axis clamping | 7 (`scroll_axis_tests`) | 0 heap allocs warm |
| `0006-core-hover-event.patch` | 28.8 KB | Adds `View.on_hover` (`Enter`/`Move`/`Leave` local coords, `.None` no rebuild, first handler wins, scroll no-op) | 2 (`hover_handler_tests`) | 0 heap allocs warm; 374–396 ns/event |
| `0007-core-linux-buttons.patch` | 13.7 KB | Linux Wayland/X11 right/middle pointer buttons in `EV_DOWN`/`EV_UP` mods; routes to `on_input` with button identity | 2 (`secondary_click_tests`) | — |
| `0008-core-popover-anchor.patch` | 19.1 KB | Popover anchored to node rect via side/align and viewport clamp; transparent backdrop outside-click dismissal without scrim | 2 (`popover_anchor_tests`) | 4.4–4.9 µs/frame |
| `linux-image-rounded-clip.patch` | 5.9 KB | Masks images with own/per-corner radii and rounded `clip_children`; leaves unrounded inherited clip rect intact | 4 (`image_clip_tests`) | GPU submit +~2 µs |
| `linux-static-headless-render.patch` | 6.2 KB | `--headless-render` is silent/inbox-only by default (no synthetic Tab/Space/`a` state mutation); smoke input script opt-in via `BLOOD_UI_HEADLESS_SCRIPT=1` | 1 (`static_render_tests`) | — |
| `linux-svg-icons.patch` | 58.1 KB | Pure-Blood SVG vector icon parser/tessellator + `View.svg_icon` rendering (icons draw on Linux) | 5 (`svg_icon_tests`) | 0 heap allocs warm; GPU submit p50 ~75 µs |
| `linux-vendor-test-paths.patch` | 44.2 KB | Vendor-only test path updates (`pkg/ui` -> `vendor/ui`) for worker test copies; no upstream behavior change | existing `linux_shell_tests` paths | — |
| `linux-wheel-axis.patch` | 15.9 KB | Linux Wayland horizontal axis/discrete/value120 + modifier/precise encoding and X11 wheel/button mapping into `HostEvent` | 1 (`linux_shell_tests` addition) | — |

Worker test files are dropped from source patches by the harness, so the upstream suite above remains pure upstream tests.
