# `--headless-render` injects a scripted input sequence before saving the frame

reproduced: yes

## Expected
Running an app binary with `--headless-render out.png` renders the app's current (initial) state, like a screenshot.

## Actual
The Linux shell's default headless event source sends synthetic input: move to center, Tab, Space, Right, Down, typed `'a'`, Ctrl+Super+F, then 120 Hz ticks until 240 frames and quit (`headless_next_event` in `shell_linux.c`). A button activated by Space changes state before the capture:
Initial state draws a red background `(200,0,0,255)`; the saved center pixel is green `(0,200,0,255)` (clicked state). The log reports:
```
saved PNG: .../repro_h.png (ok)
ui headless run (...): last frame: 2 quads, 1 text runs, ...
frames: 1 paint, 0 relayout, 2 rebuild
```

## Minimal repro
Package entry `repro_h.main`:
```blood
@derive(Copy, Eq) enum Msg { Click }
@derive(Copy) struct St { clicked: bool = false }
fn draw(s: St, mut v: ui.View<Msg>) {
    let bg = v.style(ui.Style { bg: .Some(if s.clicked {
        ui.Color.srgb(0u8, 200u8, 0u8, 1.0)
    } else {
        ui.Color.srgb(200u8, 0u8, 0u8, 1.0)
    }) })
    v.col("root", ui.Box { w: .Fill, h: .Fill, style: bg }, |mut v| {
        v.button("b", "Click", Msg.Click)
    })
}
fn on(mut s: St, move m: Msg, mut _cmds: ui.Cmds<Msg>) {
    match move m { Msg.Click => s.clicked = true }
}
pub fn main() -> u8 {
    provide { ui.WindowHost } { ui.app.run("repro_h", 200.0, 120.0, St {}, draw, on) }
}
```
Build and run: `blood build repro_h.main -o repro_h && ./repro_h --headless-render repro_h.png`. Read pixel center: `(0,200,0,255)` instead of initial red `(200,0,0,255)`.

## Workaround
Use `--headless-daemon` or pass custom events; do not rely on `--headless-render` for initial-state snapshots when controls are focusable.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
