# Vendored pkg/ui

`ui` and `ui.*` are Blood v0.0.19's `pkg/ui` (commit `2d107f13`) with the patches in `patches/`. The compiler and locked packages use 0.0.26. The UI stays on a separate pin to retain horizontal scrolling, rounded artwork, custom icons and text rendering.

| Upstream | Here |
| --- | --- |
| `pkg/ui` | `ui` |
| `pkg/ui/app`, `authority`, `doc`, `handoff`, `render_plan`, `tokens` | `ui.app`, `ui.authority`, … |
| `pkg/ui/android`, `desktop`, `examples`, `inbox`, `terminal`, `web`, and most tests | Not copied |

Two things are in no patch, because they are binary or not Blood's: `ui/fonts/` (Inter and IBM Plex Mono with their licenses) and `ui/linux/third_party/webgpu/` (the headers of wgpu-native v29).

```sh
tools/vendor.sh check        # vendor/ is upstream with these patches and nothing else; CI runs it
tools/vendor.sh test         # upstream's own tests on the patched files
tools/vendor.sh repro e      # the program of an issue draft, on upstream's files
```

## Patches

They apply in the order of their numbers. Nothing is filed with Blood yet: "Draft" is a report in `issues/` that is ready to send. Blood 0.0.26 handles grouped clicks, secondary buttons, headless input, Windows icons and mouse leave. The older UI still needs those patches. Its Linux glyph cache was faster in a scroll test than the 0.0.26 text renderer. Patch 05 was removed: ytm now calls `Window.replace_image` through `Runner.with_window` and redraws after the batch.

| Patch | Why | Draft | Tests in `ui/` |
| --- | --- | --- | --- |
| 01 vendor-layout | Manifests and test paths for this folder; no library search path | [a](issues/a-fno-gnu-inline-asm.md), [b](issues/b-external-header-includes.md) | |
| 02 core-on-click-group | `on_click` after a row or column is for all of it, not for its last child | [e](issues/e-on-click-last-descendant.md) | `on_click_group` |
| 03 core-text-ellipsis | `label_fit`, `text_fit`, `text_box_fit`: cut long text with "…" | [i](issues/i-no-text-ellipsis.md) | `text_fit` |
| 04 core-font-rebind | The default faces can use our fonts | [j](issues/j-default-font-rebind.md) | `font_rebind` |
| 06 core-scroll-axis | `scroll_x` and `scroll_both`; Shift and the wheel scroll sideways | [n](issues/n-no-horizontal-scroll.md) | `scroll_axis` |
| 07 core-hover-event | `on_hover`: enter, move and leave with the position | | `hover_handler` |
| 08 core-popover-anchor | A popover next to the control that opened it | | `popover_anchor` |
| 09 core-memo-messages | A memoized part keeps its messages instead of copying them each frame | | `memo_msg_ownership` |
| 10 core-a11y-gate | No accessibility tree for a window that cannot send one | | `a11y_capability` |
| 11 core-motion-skip | No animation pass when the layout is the same | | `motion_shape_skip` |
| 12 linux-pointer-buttons | Right and middle click | | `secondary_click` |
| 13 linux-rounded-images | Images with round corners | [g](issues/g-linux-rounded-image-clip.md) | `image_clip` |
| 14 linux-headless-input | `--headless-render` draws the first state, without made-up key presses | [h](issues/h-headless-render-scripted-input.md) | `static_render` |
| 15 core-svg-icons | `svg_icon`: our icons, the same on each system | [f](issues/f-linux-icons.md) | `svg_icon` |
| 16 linux-wheel-axis | Horizontal and high-resolution wheels on Wayland and X11 | | `linux_shell` |
| 17 linux-glyph-cache | Shape a text once, not each frame | | `linux_shell` |
| 18 linux-present-nowait | A frame does not wait for the GPU | | `linux_shell` |
| 19 win-window-icon | The window shows the program's icon | | |
| 20 win-mouse-leave | Hover ends when the pointer leaves the window | | |
| 21 win-pointer-buttons | Right and middle click | | `secondary_click` |
| 22 win-present-skip | Do not draw the same frame again | | |
| 23 core-svg-curves | Smooth circles in icons | | in `svg_icon.blood` |
| 24 core-pixel-snap | Sharp edges at 125% and 150% | | `pixel_snap` |
| 25 core-triangle-seams | No gaps in filled icons | | `pixel_snap` |
| 26 linux-x11-on-gnome | A window frame on GNOME, which gives Wayland windows none | | |
| 27 core-builtin-fonts | Inter and IBM Plex Mono inside the program, with 1.25 em lines | [m](issues/m-no-line-height-control.md) | `builtin_font` |
| 28 win-skia-text | Text as Chromium draws it | | |
| 29 win-dpi-sync | The right size on a second display | | |
| 30 win-titlebar | The app draws the titlebar | | |
| 31 core-wheel-distance | One wheel notch scrolls as far as in Chromium | | `linux_shell` |
| 32 core-image-slots | 1024 images at a time, not 256 | | `app/artwork_tests.blood` |
| 33 core-icon-masks | Cache and tint the app's icon masks at the display scale on Linux and Windows | | `app/view/player_bar_tests.blood` |
| 34 blood-026 | Document accessors, storable messages and Linux library declarations for the 0.0.26 compiler | | `linux_shell` |

Drafts without a patch: [c](issues/c-blood-cc-wrapper-name.md) (`tools/cc/clang` has the name Blood wants), [d](issues/d-broken-workspace-member.md), [l](issues/l-alpha-blending-linear-space.md) (the theme uses opaque colors), [o](issues/o-generic-helper-closure-refused.md).

## Change or add a patch

```sh
tools/vendor.sh tree /tmp/ui    # one Git commit per patch
```

Edit `vendor/` in that folder and commit, or amend with `git rebase -i`. Then write each commit back:

```sh
cd /tmp/ui
git diff --no-renames --abbrev=10 COMMIT~1 COMMIT > …/vendor/patches/NN-AREA-SUBJECT.patch
```

AREA is `core`, `linux` or `win`. Copy the changed files to `vendor/`, add a row above and run `tools/vendor.sh check`.

## Upstream's tests

On 24 Dec 2026, Linux with clang 23: 9 of 1289 tests fail without our patches, and 11 of 1290 with them. The two new failures are in `win_shell_tests`, which compares the text of the Windows sources:

- It wants no right and middle click. Patch 21 adds them.
- It wants the text settings of the original. Patch 28 replaces them.

Of the other nine, four are in `pkg/abi`, which we do not change; we have not looked for their cause. The rest need the Menlo font, macOS, a file outside `pkg/ui`, or other rounding of text widths.
