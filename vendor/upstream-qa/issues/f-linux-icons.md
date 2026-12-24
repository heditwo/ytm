# No Linux icon rendering: IconRun/system_symbol draws nothing

reproduced: yes

## Expected
`v.system_symbol("sym", "star.fill", 32.0, 24.0, 0u8, ui.IconTint.StyleInk)` draws an icon on the Linux headless renderer.

## Actual
The rendered frame has zero non-white pixels (actual ink count 0):
```
assert failed in repro:repro.f_tests.system_symbol draws pixels on Linux headless wgpu (pkg/repro/repro_f_tests.blood:33)
0 <= 0
```
The Linux shell ignores `IconRun` (`shell_linux.c` present functions have `(void)icons; (void)icon_count;`) and `wgpu_linux.c` has no icon rendering path. SF Symbol, file, emoji and prewarm icons all produce no pixels on Linux.

## Minimal repro
```blood
@derive(Copy, Eq) enum Msg { Nop }
fn draw(_s: u64, mut v: ui.View<Msg>) {
    let bg = v.style(ui.Style { bg: .Some(ui.Color.srgb(255u8, 255u8, 255u8, 1.0)) })
    v.col("root", ui.Box { w: .Fill, h: .Fill, style: bg }, |mut v| {
        v.system_symbol("sym", "star.fill", 32.0, 24.0, 0u8, ui.IconTint.StyleInk)
    })
}
test "icon pixels" {
    provide { ui.WindowHost } {
        let sh = ui.Window.open(32.0, 32.0, "icon", ui.tokens.Theme.Light,
            ui.SurfaceMode.Headless { scale: ui.BackingScale.Retina2x })
        let sc = ui.Scene.new<Msg>(32.0, 32.0)
        sc.invalidate()
        let kind = ui.Scene.step_host_with(mut sc, 0u64, mut sh, |s, mut v| draw(s, mut v))
        let _ = ui.Window.present(mut sh, mut sc, kind, false)
        let px: buf<u8> = std.buf.filled<u8>(64u64 * 64u64 * 4u64, 0u8)
        let dst: [u8] = std.buf.slice_mut<u8>(mut px, 0u64, 64u64 * 64u64 * 4u64)
        sh.read_pixels(mut dst)
        let ink: u64 = 0u64
        for i in 0..(64u64 * 64u64) {
            let b = i * 4u64
            if px[b + 2u64] < 200u8 || px[b + 1u64] < 200u8 || px[b] < 200u8 { ink += 1u64 }
        }
        assert ink > 0u64
    }
}
```

## Workaround
Draw icons as canvas strokes/triangles or add a pure-Blood SVG vector icon path (`ui.SvgIcon` / `View.svg_icon`).

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
