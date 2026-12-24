# Upstream pkg/ui QA — ui-upstream-qa

Harness: `vendor/upstream-qa/run.sh [PATCH_DIR...]`. It lays pristine vendored packages out as `pkg/ui`, `pkg/ui/app`, `pkg/ui.*` in a scratch workspace (upstream tests resolve `pkg/ui/...`), restores every upstream `*_tests.blood` from the cache, restores non-.blood fixtures needed by tests (android/host assets, examples/smoke.blood), drops test-file hunks from incoming patches, applies source patches, then runs `blood test --format=json` per test file with resume/checkpoint in `runs/<label>-<hash>/results.jsonl`.

Environment: Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1. Queue wrapper used for every blood command (BLOOD_DB=.blood/db-qa).

## Baseline (unpatched vendored freezer / pristine tests)

101 test files, 101 targets; 95 files PASS, 5 FAIL (5 failing tests), 1 REFUSED (0 tests). Total tests: 1282 (1277 passed, 5 failed, 0 skipped-reported).

Run dir: `vendor/upstream-qa/runs/unpatched-none/`

| Test file | Status | Passed/Picked | Failed | Refused | Time | Classification / notes |
|---|---|---:|---:|---:|---:|---|
| `pkg/ui.authority/authority_tests.blood` | PASS | 24/24 | 0 | 0 | 0.02s | PASS |
| `pkg/ui.doc/doc_tests.blood` | PASS | 26/26 | 0 | 0 | 1.07s | PASS |
| `pkg/ui.handoff/handoff_tests.blood` | PASS | 17/17 | 0 | 0 | 2.61s | PASS |
| `pkg/ui.render_plan/plan_tests.blood` | PASS | 20/20 | 0 | 0 | 1.31s | PASS |
| `pkg/ui.tokens/dtcg_tests.blood` | PASS | 14/14 | 0 | 0 | 5.62s | PASS |
| `pkg/ui.tokens/rich_text_tests.blood` | PASS | 18/18 | 0 | 0 | 0.6s | PASS |
| `pkg/ui.tokens/spec_tests.blood` | PASS | 9/9 | 0 | 0 | 0.62s | PASS |
| `pkg/ui.tokens/text_tests.blood` | PASS | 28/28 | 0 | 0 | 0.81s | PASS |
| `pkg/ui.tokens/theme_table_tests.blood` | PASS | 11/11 | 0 | 0 | 0.54s | PASS |
| `pkg/ui.tokens/theme_tests.blood` | PASS | 8/8 | 0 | 0 | 0.54s | PASS |
| `pkg/ui.tokens/tokens_tests.blood` | PASS | 6/6 | 0 | 0 | 2.02s | PASS |
| `pkg/ui/a11y_tests.blood` | PASS | 27/27 | 0 | 0 | 6.79s | PASS |
| `pkg/ui/android_vk_tests.blood` | PASS | 2/2 | 0 | 0 | 3.65s | PASS: harness restores android/host C test assets |
| `pkg/ui/app/guide_tests.blood` | REFUSED | 0/0 | 0 | 1 | 0.15s | REFUSED: guide source example, no test declarations (no matching tests) |
| `pkg/ui/app/runner_internal_tests.blood` | PASS | 19/19 | 0 | 0 | 6.92s | PASS |
| `pkg/ui/app/runner_tests.blood` | PASS | 7/7 | 0 | 0 | 5.97s | PASS |
| `pkg/ui/audit_tests.blood` | PASS | 13/13 | 0 | 0 | 3.05s | PASS |
| `pkg/ui/canvas_tests.blood` | PASS | 22/22 | 0 | 0 | 5s | PASS |
| `pkg/ui/choice_tests.blood` | PASS | 6/6 | 0 | 0 | 1.87s | PASS |
| `pkg/ui/contract_tests.blood` | PASS | 8/8 | 0 | 0 | 4.93s | PASS |
| `pkg/ui/drag_tests.blood` | PASS | 5/5 | 0 | 0 | 3.71s | PASS |
| `pkg/ui/engine_layout_tests.blood` | FAIL | 4/5 | 1 | 0 | 4.23s | FAIL (env): line 114 needs macOS Menlo font; not installed (fc-match Menlo -> Liberation Sans) |
| `pkg/ui/engine_memo_tests.blood` | PASS | 29/29 | 0 | 0 | 5.18s | PASS |
| `pkg/ui/engine_motion_tests.blood` | PASS | 17/17 | 0 | 0 | 20.43s | PASS |
| `pkg/ui/engine_render_tests.blood` | PASS | 5/5 | 0 | 0 | 2.6s | PASS: one Metal-only test skipped by target_os gate |
| `pkg/ui/engine_scale_tests.blood` | PASS | 17/17 | 0 | 0 | 3.51s | PASS: two Metal-only tests skipped by target_os gate |
| `pkg/ui/engine_v2_integration_tests.blood` | PASS | 16/16 | 0 | 0 | 5.28s | PASS |
| `pkg/ui/engine_v2_review_tests.blood` | PASS | 12/12 | 0 | 0 | 4.52s | PASS |
| `pkg/ui/fade_exit_ghost_tests.blood` | PASS | 11/11 | 0 | 0 | 5.8s | PASS |
| `pkg/ui/field_offsets_tests.blood` | PASS | 9/9 | 0 | 0 | 3.94s | PASS |
| `pkg/ui/focus_visible_tests.blood` | PASS | 9/9 | 0 | 0 | 8.46s | PASS |
| `pkg/ui/frame_buffers_phase1_tests.blood` | PASS | 6/6 | 0 | 0 | 5.93s | PASS |
| `pkg/ui/gpu_abi_tests.blood` | PASS | 42/42 | 0 | 0 | 20.97s | PASS |
| `pkg/ui/grapheme_cluster_tests.blood` | PASS | 5/5 | 0 | 0 | 5.98s | PASS |
| `pkg/ui/host_quick_wins_tests.blood` | PASS | 5/5 | 0 | 0 | 11.31s | PASS |
| `pkg/ui/hover_query_tests.blood` | PASS | 13/13 | 0 | 0 | 8.38s | PASS |
| `pkg/ui/input_handler_tests.blood` | PASS | 50/50 | 0 | 0 | 18.83s | PASS |
| `pkg/ui/interaction_tests.blood` | PASS | 14/14 | 0 | 0 | 1.74s | PASS |
| `pkg/ui/kit/button_tests.blood` | PASS | 7/7 | 0 | 0 | 4.06s | PASS |
| `pkg/ui/kit/checkbox_tests.blood` | PASS | 6/6 | 0 | 0 | 5.76s | PASS |
| `pkg/ui/kit/controls_tests.blood` | PASS | 6/6 | 0 | 0 | 5.61s | PASS |
| `pkg/ui/kit/overlays_tests.blood` | PASS | 7/7 | 0 | 0 | 4.42s | PASS |
| `pkg/ui/kit/rolling_number_tests.blood` | PASS | 8/8 | 0 | 0 | 14.68s | PASS |
| `pkg/ui/kit/segments_choice_tests.blood` | PASS | 3/3 | 0 | 0 | 6.33s | PASS |
| `pkg/ui/kit/select_tests.blood` | PASS | 7/7 | 0 | 0 | 5.38s | PASS |
| `pkg/ui/kit/switch_tests.blood` | PASS | 10/10 | 0 | 0 | 9.49s | PASS |
| `pkg/ui/kit/tabs_tests.blood` | PASS | 6/6 | 0 | 0 | 5.08s | PASS |
| `pkg/ui/kit/widgets_tests.blood` | PASS | 8/8 | 0 | 0 | 9.15s | PASS |
| `pkg/ui/layers_tests.blood` | PASS | 11/11 | 0 | 0 | 1.99s | PASS |
| `pkg/ui/layout_lint_tests.blood` | PASS | 21/21 | 0 | 0 | 7.33s | PASS |
| `pkg/ui/lint_tests.blood` | PASS | 1/1 | 0 | 0 | 6.54s | PASS |
| `pkg/ui/linux_shell_tests.blood` | PASS | 25/25 | 0 | 0 | 12.94s | PASS: live-GPU cases return early unless wgpu-native is in /usr/local (here ~/.local/opt); rest run headless Vulkan |
| `pkg/ui/live_box_tests.blood` | PASS | 9/9 | 0 | 0 | 4.36s | PASS |
| `pkg/ui/mac_display_link_tests.blood` | PASS | 2/2 | 0 | 0 | 3.1s | PASS: mac-only tests gate return (skipped on Linux) |
| `pkg/ui/mac_shell_tests.blood` | FAIL | 25/26 | 1 | 0 | 7.21s | FAIL (platform): line 734 set_glass expected true on headless Linux (macOS guard too late); other mac tests skip |
| `pkg/ui/mac_smoke_tests.blood` | PASS | 9/9 | 0 | 0 | 3.29s | PASS: mac-only runtime tests gate return (skipped on Linux) |
| `pkg/ui/measure_text_tests.blood` | PASS | 19/19 | 0 | 0 | 7.67s | PASS |
| `pkg/ui/motion_tests.blood` | PASS | 6/6 | 0 | 0 | 1.53s | PASS |
| `pkg/ui/on_click_tests.blood` | PASS | 1/1 | 0 | 0 | 3.8s | PASS |
| `pkg/ui/opt_in_motion_tests.blood` | PASS | 4/4 | 0 | 0 | 5.32s | PASS |
| `pkg/ui/paint_rect_tests.blood` | PASS | 7/7 | 0 | 0 | 4.83s | PASS |
| `pkg/ui/paint_text_tests.blood` | PASS | 3/3 | 0 | 0 | 3.04s | PASS |
| `pkg/ui/phase0_contract_tests.blood` | PASS | 12/12 | 0 | 0 | 4.68s | PASS |
| `pkg/ui/pointer_cursor_tests.blood` | PASS | 3/3 | 0 | 0 | 1.87s | PASS |
| `pkg/ui/quick_wins_tests.blood` | PASS | 10/10 | 0 | 0 | 3.61s | PASS |
| `pkg/ui/render_queue_tests.blood` | PASS | 7/7 | 0 | 0 | 1.93s | PASS |
| `pkg/ui/round21_a11y_spring_tests.blood` | PASS | 2/2 | 0 | 0 | 3.05s | PASS |
| `pkg/ui/round21_field_tests.blood` | FAIL | 7/8 | 1 | 0 | 7.98s | FAIL (platform): line 165 Linux host leaves ime_dirty set after flush_offscreen; mac-only cases skip |
| `pkg/ui/round21_metal_tests.blood` | PASS | 5/5 | 0 | 0 | 4.74s | PASS: mac-only tests gate return (skipped on Linux) |
| `pkg/ui/rounded_clip_tests.blood` | FAIL | 3/4 | 1 | 0 | 6.47s | FAIL (fixture): reads Blood-repo-only tools/ui-preview/build.sh (absent from cached pkg/ui + vendor) |
| `pkg/ui/run_tests.blood` | PASS | 13/13 | 0 | 0 | 9.89s | PASS |
| `pkg/ui/s_tier_input_tests.blood` | PASS | 37/37 | 0 | 0 | 35.12s | PASS |
| `pkg/ui/s_tier_layout_tests.blood` | FAIL | 5/6 | 1 | 0 | 9.53s | FAIL (env): line 75 float boundary 147.28125 <= 147.28125 false (host FreeType/metrics rounding) |
| `pkg/ui/s_tier_motion_a11y_tests.blood` | PASS | 8/8 | 0 | 0 | 14.22s | PASS |
| `pkg/ui/scene_helpers_tests.blood` | PASS | 3/3 | 0 | 0 | 6.44s | PASS |
| `pkg/ui/scope_rect_tests.blood` | PASS | 5/5 | 0 | 0 | 7.14s | PASS |
| `pkg/ui/scope_tests.blood` | PASS | 20/20 | 0 | 0 | 6.85s | PASS |
| `pkg/ui/scroll_phase_tests.blood` | PASS | 4/4 | 0 | 0 | 6.02s | PASS |
| `pkg/ui/session/session_tests.blood` | PASS | 3/3 | 0 | 0 | 2.13s | PASS |
| `pkg/ui/sidecar_trim_tests.blood` | PASS | 7/7 | 0 | 0 | 9.43s | PASS |
| `pkg/ui/simple_field_tests.blood` | PASS | 20/20 | 0 | 0 | 18.56s | PASS |
| `pkg/ui/slab_layout_tests.blood` | PASS | 37/37 | 0 | 0 | 7.8s | PASS |
| `pkg/ui/slab_motion_tests.blood` | PASS | 27/27 | 0 | 0 | 8.87s | PASS |
| `pkg/ui/slab_tests.blood` | PASS | 36/36 | 0 | 0 | 7.87s | PASS |
| `pkg/ui/spring_book_tests.blood` | PASS | 35/35 | 0 | 0 | 7.24s | PASS |
| `pkg/ui/spring_tests.blood` | PASS | 13/13 | 0 | 0 | 0.87s | PASS |
| `pkg/ui/step_tests.blood` | PASS | 34/34 | 0 | 0 | 21.73s | PASS |
| `pkg/ui/text_edit_core_tests.blood` | PASS | 11/11 | 0 | 0 | 5.77s | PASS |
| `pkg/ui/text_field_tests.blood` | PASS | 18/18 | 0 | 0 | 11.47s | PASS |
| `pkg/ui/text_metrics_phase1_tests.blood` | PASS | 8/8 | 0 | 0 | 7.86s | PASS |
| `pkg/ui/text_metrics_tests.blood` | PASS | 3/3 | 0 | 0 | 1.43s | PASS |
| `pkg/ui/theme_scope_tests.blood` | PASS | 7/7 | 0 | 0 | 2.21s | PASS |
| `pkg/ui/track_tests.blood` | PASS | 11/11 | 0 | 0 | 1.9s | PASS |
| `pkg/ui/view_ergonomics_tests.blood` | PASS | 22/22 | 0 | 0 | 9.27s | PASS |
| `pkg/ui/view_scope_guards_tests.blood` | PASS | 3/3 | 0 | 0 | 2.79s | PASS |
| `pkg/ui/wave_b2_tests.blood` | PASS | 11/11 | 0 | 0 | 11.8s | PASS |
| `pkg/ui/wave_b3_tests.blood` | PASS | 11/11 | 0 | 0 | 12.9s | PASS |
| `pkg/ui/wave2_perf_tests.blood` | PASS | 4/4 | 0 | 0 | 2.86s | PASS |
| `pkg/ui/win_shell_tests.blood` | PASS | 17/17 | 0 | 0 | 3.78s | PASS: Windows runtime tests gate on target_os==2 (skip); source-inspection test runs |
| `pkg/ui/window_host_tests.blood` | PASS | 26/26 | 0 | 0 | 22.52s | PASS: live checks use headless Vulkan/wgpu-native via compiler wrapper |
| `pkg/ui/window_run_tests.blood` | PASS | 4/4 | 0 | 0 | 3.55s | PASS |

### Baseline failures (all pre-existing, unrelated to patches)
- `engine_layout_tests.blood:114`: Menlo font not installed on this host -> `Window.font(FACE_USER, "Menlo", 0)` false.
- `mac_shell_tests.blood:734`: Linux headless `Window.set_glass` returns false; test is macOS-only but guard starts at line 743, after assertion.
- `round21_field_tests.blood:165`: `flush_offscreen` does not clear `core.ime_dirty` on Linux host (macOS IME test path).
- `rounded_clip_tests.blood`: fails reading `tools/ui-preview/build.sh`, not in cached `pkg/ui` and not vendored.
- `s_tier_layout_tests.blood:75`: exact float compare `147.28125 <= 147.28125` fails due host/layout float rounding.
- `app/guide_tests.blood`: guide example, no tests -> `blood test` reports refused "no matching tests".

### Skip / platform classification
- macOS-only files/tests gate with `if std.os.target_os() != 1u8 { return }` and report pass without executing: `mac_display_link_tests`, `mac_smoke_tests`, `round21_metal_tests`, most of `mac_shell_tests` / `round21_field_tests`, one `engine_render_tests` case, two `engine_scale_tests` cases.
- Windows-only tests in `win_shell_tests` gate on `target_os() != 2u8`; the cross-platform source-contract test runs.
- Linux live-GPU checks in `linux_shell_tests` return early unless `/usr/local/include/webgpu/webgpu.h` or `/usr/local/lib/libwgpu_native.so` exist (this box has wgpu-native in `~/.local/opt/wgpu-native`); other Linux tests run real headless Vulkan through the compiler wrapper.
- Tests that shell out (clang smoke/C ABI tests in `android_vk_tests`, `linux_shell_tests`, `window_host_tests`, `gpu_abi_tests`) run the host clang; no physical display/window/audio is needed.


## Run: ui-linux patches only (02:49 snapshot, hash b30950b8)

Command: `vendor/upstream-qa/run.sh /home/hedi/Work/worktrees/ytm/blood-work/ui-linux/blood/vendor/patches` (4 linux patches as of 02:49; test-file patch hunks dropped by harness). Run dir: `runs/patches-b30950b8/`.

Summary: 95 PASS, 5 FAIL, 1 REFUSED; total tests 1282 (1276 passed, 6 failed; refused=1 file with no tests). Baseline was 1282 (1277 passed, 5 failed).

### Regressions vs baseline
- `pkg/ui/mac_shell_tests.blood`: baseline FAIL 25/26 (failed 1) -> patched FAIL 24/26 (failed 2)
  - `ui.mac_shell_tests.an image box encodes one 64-byte ImageInst at its presented rect, clip and opacity, and a text run names its face`: blood failure: assert failed in ui:ui.mac_shell_tests.an image box encodes one 64-byte ImageInst at its presented rect, clip and opacity, and a text run names its face#bb385c3263d7 (pkg/ui/mac_shell_tests.blood:273)
1.60000000e+02 != 2.00000000e+02

  - `ui.mac_shell_tests.macOS shell syncs NSWindow appearance and keeps standard windows opaque with lazy glass/frost views`: blood failure: assert failed in ui:ui.mac_shell_tests.macOS shell syncs NSWindow appearance and keeps standard windows opaque with lazy glass/frost views#9b7f1d63f6fa (pkg/ui/mac_shell_tests.blood:734)


New failure is in `mac_shell_tests.blood:273` (`an image box encodes one 64-byte ImageInst...`): the Linux rounded-image-clip patch intersects the image clip with the image rect, so `ImageInst.clip` width becomes 160 instead of the pane clip width 200 (`1.6e2 != 2.0e2`). It is a cross-platform upstream contract regression from the Linux clip change.

## Run: all current patches (10 patches as of 03:30, hash ad4bb4d9)

Command: `vendor/upstream-qa/run.sh /home/hedi/Work/worktrees/ytm/blood-work/ui-linux/blood/vendor/patches` (the ui-linux patches dir also contains the 5 ui-core patches; ui-core dir has the same 5 core patches). Run dir: `runs/patches-ad4bb4d9/`.

Patch notes: applying the 5 ui-core patches on top of pristine conflicts on `ui/view.blood` and `ui/README.md` (`core-text-fit-ellipsis` overlaps `core-font-rebind` / `core-on-click-group` / `core-scroll-axis`). The harness detected the rejects and synced the final conflicting files from the sibling worker vendor snapshot; the resulting tree matches the workers' combined source snapshot (excluding tests). Test-file hunks in patches are dropped so the suite always runs upstream tests.

Summary: 95 PASS, 5 FAIL, 1 REFUSED; total tests 1282 (1276 passed, 6 failed). Baseline: 1282 (1277 passed, 5 failed); ui-linux-only: 1282 (1276 passed, 6 failed).

### Regressions vs baseline
- `pkg/ui/mac_shell_tests.blood`: baseline FAIL 25/26 (failed 1) -> patched FAIL 24/26 (failed 2)
  - `ui.mac_shell_tests.an image box encodes one 64-byte ImageInst at its presented rect, clip and opacity, and a text run names its face`: blood failure: assert failed in ui:ui.mac_shell_tests.an image box encodes one 64-byte ImageInst at its presented rect, clip and opacity, and a text run names its face#bb385c3263d7 (pkg/ui/mac_shell_tests.blood:273)
1.60000000e+02 != 2.00000000e+02

  - `ui.mac_shell_tests.macOS shell syncs NSWindow appearance and keeps standard windows opaque with lazy glass/frost views`: blood failure: assert failed in ui:ui.mac_shell_tests.macOS shell syncs NSWindow appearance and keeps standard windows opaque with lazy glass/frost views#9b7f1d63f6fa (pkg/ui/mac_shell_tests.blood:734)


No baseline failure was fixed; no other upstream test changed status. The regression is the same one seen with ui-linux patches alone: the Linux rounded-image clip change intersects `ImageInst.clip` with the image rect, shrinking clip width from 200 to 160 on a 160x120 image inside a 200x60 pane (mac_shell_tests.blood:273).


## Run: regenerated patches (10 patches as of 04:03, hash 1001e37e)

Command: `vendor/upstream-qa/run.sh /home/hedi/Work/worktrees/ytm/blood-work/ui-core/blood/vendor/patches /home/hedi/Work/worktrees/ytm/blood-work/ui-linux/blood/vendor/patches`. Harness dedupes by logical patch name and picks the newest mtime: ui-core regenerated ordered `0001..0005` core patches (03:49), ui-linux updated `linux-image-rounded-clip.patch` (03:55) and `linux-svg-icons.patch` (04:03) plus other linux patches. All 10 applied cleanly with no conflicts and no vendor-sync fallback. Run dir: `runs/patches-1001e37e/`.

Summary: 95 PASS, 5 FAIL, 1 REFUSED; total tests 1282 (1277 passed, 5 failed, 0 skipped-reported). Identical pass/fail set to baseline.

### Regressions vs baseline
- None.

The earlier ui-linux image-clip regression (`mac_shell_tests.blood:273`, ImageInst clip width 160 vs 200) is fixed by the updated `linux-image-rounded-clip.patch`: it now only intersects the image clip when inherited or own clip radii are actually rounded, so the unrounded `clip_children` image keeps the inherited 200x60 clip and `mac_shell_tests` returns to baseline 25/26. All other patch effects preserve the baseline suite (remaining failures are the same 5 pre-existing host/fixture failures: engine_layout font, mac_shell set_glass, round21_field ime_dirty, rounded_clip missing tools/ui-preview, s_tier_layout float boundary; app/guide_tests remains refused/no-tests).


## Run: main-tree final patch set (13 patches, hash 4b8e2f14)

Command: `vendor/upstream-qa/run.sh /home/hedi/Work/worktrees/ytm/blood-rewrite/blood/vendor/patches`. 13 patches: core `0001..0008` (`on-click-group`, `text-fit-ellipsis`, `font-rebind`, `runner-replace-image`, `scroll-axis`, `hover-event`, `linux-buttons`, `popover-anchor`) plus `linux-image-rounded-clip`, `linux-static-headless-render`, `linux-svg-icons`, `linux-vendor-test-paths`, `linux-wheel-axis`. All 13 applied sequentially to pristine packages (`vendor/upstream-qa/pristine/`) with **zero conflicts and no fallback sync**. Run dir: `runs/patches-4b8e2f14/`.

Summary: 95 PASS, 5 FAIL, 1 REFUSED; total tests 1282 (1277 passed, 5 failed, 0 skipped-reported). Identical pass/fail set to baseline.

### Regressions vs baseline
- None.

Same 5 pre-existing baseline failures remain unchanged (engine_layout Menlo font, mac_shell Linux set_glass assertion, round21_field Linux ime_dirty, rounded_clip missing tools/ui-preview, s_tier_layout float boundary); app/guide_tests remains refused/no-tests. The earlier image-clip regression stays fixed.

