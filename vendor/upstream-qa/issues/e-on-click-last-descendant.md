# `View.on_click` after a container attaches to its last descendant, not the container

reproduced: yes

## Expected
`v.on_click(msg)` called after closing a container targets that container, so clicks anywhere in its bounds deliver `msg`.

## Actual
`View.on_click` targets the last closed node in scope (here the label). A click in the empty part of the 200x60 row gives `app.clicks == 0`:
```
assert failed in repro:repro.e_tests.on_click after a closed col row should target the container, not its label (pkg/repro/repro_e_tests.blood:34)
0 != 1
```
Only clicking the label's bounds fires the message. Calling `v.on_click` while the container is open (before children) targets the container.

## Minimal repro
```blood
@derive(Copy, Eq) enum Msg { Row }
@derive(Copy) struct App { clicks: u64 = 0u64 }
fn draw(_s: App, mut v: ui.View<Msg>) {
    v.col("row", ui.Box { w: .Fixed { pt: 200.0 }, h: .Fixed { pt: 60.0 } }, |mut v| {
        v.label("Item")
    })
    v.on_click(.Row)
}
fn on(mut s: App, move m: Msg, move cmds: ui.Cmds<Msg>) -> ui.Cmds<Msg> {
    match move m { Msg.Row => s.clicks += 1u64 }
    cmds
}
test "row click" {
    let app = App {}
    let w = ui.Scene.open<Msg>(64u64, 200.0, 60.0)
    let sh = ui.FakeShell {}
    w.prefer(.Instant)
    let _ = w.step_with(app, mut sh, ui.OutlineText {}, draw)
    // Move/Down/Up at x=100,y=45 over the row's empty lower area:
    w.input_with(mut app, .Move { x: 100.0, y: 45.0 }, draw, on)
    w.input_with(mut app, .Down { x: 100.0, y: 45.0 }, draw, on)
    w.input_with(mut app, .Up { x: 100.0, y: 45.0 }, draw, on)
    assert app.clicks == 1u64
}
```

## Workaround
Call `v.on_click` before adding children, or use `open_row`/`open_col` + `v.on_click` + `body` (as `ytm.theme.click_row` does).

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
