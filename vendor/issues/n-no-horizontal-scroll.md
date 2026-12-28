# No horizontal scroll container (vertical `View.scroll` only; wheel dx ignored)

reproduced: yes

## Expected
A scroll container can scroll horizontally (or has an axis option), so an overflowing row receives trackpad/wheel `dx` deltas and moves left.

## Actual
`View.scroll` / `View.open_scroll` are vertical columns only; `Input.Wheel` has `dx` but `Scene.on_wheel` consumes only `dy`. After a horizontal wheel event `dx=80` over an overflowing 300 pt row in a 100 pt scroll viewport, the child rect stays at x=100 (no movement):
```
assert failed in repro:repro.n_tests.horizontal wheel scrolls an overflowing row inside scroll (pkg/repro/repro_n_tests.blood:40)
1.00000000e+02 >= 1.00000000e+02
```
There is no `hscroll`/axis API; wide rows are clipped (or overflow) and cannot be scrolled horizontally.

## Minimal repro
```blood
@derive(Copy, Eq) enum Msg { Nop }
@derive(Copy) struct App {}
fn draw(_s: App, mut v: ui.View<Msg>) {
    v.stack("root", ui.Box { w: .Fixed { pt: 200.0 }, h: .Fixed { pt: 100.0 } }, |mut v| {
        v.scroll("sc", ui.Box { w: .Fixed { pt: 100.0 }, h: .Fixed { pt: 60.0 } }, |mut v| {
            v.row("wide", ui.Box { w: .Fixed { pt: 300.0 }, h: .Fixed { pt: 40.0 } }, |mut v| {
                v.rect("a", ui.Box { w: .Fixed { pt: 100.0 }, h: .Fixed { pt: 40.0 } })
                v.rect("b", ui.Box { w: .Fixed { pt: 100.0 }, h: .Fixed { pt: 40.0 } })
                v.rect("c", ui.Box { w: .Fixed { pt: 100.0 }, h: .Fixed { pt: 40.0 } })
            })
        })
    })
}
fn on(mut _s: App, move _m: Msg, move cmds: ui.Cmds<Msg>) -> ui.Cmds<Msg> { cmds }
fn rect_of(w: ui.Scene<Msg>, id: ui.Id) -> ui.Rect {
    let .Some(ix) = w.slab.shown.find(id) else { assert false; return ui.Rect.zero() }
    w.slab.shown.presented[ix]
}
test "horizontal wheel scrolls an overflowing row inside scroll" {
    let app = App {}
    let w = ui.Scene.open<Msg>(64u64, 200.0, 100.0)
    let sh = ui.FakeShell {}
    w.prefer(.Instant)
    let _ = w.step_with(app, mut sh, ui.OutlineText {}, draw)
    let id = ui.key("root").child("sc").child("wide").child("b")
    let before = rect_of(w, id)
    w.input_with(mut app, .Wheel { x: 20.0, y: 20.0, dy: 0.0, dx: 80.0 }, draw, on)
    w.invalidate()
    let _ = w.step_with(app, mut sh, ui.OutlineText {}, draw)
    let after = rect_of(w, id)
    assert after.x < before.x
}
```
Run: `blood test pkg/repro/repro_n_tests.blood` -> both before and after x are `100.0`.

## Workaround
Manual drag/scroll state and translation, or a canvas; no built-in horizontal scroll container.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
