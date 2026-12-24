# Alpha compositing happens in linear sRGB, not encoded sRGB (translucent colors render too bright)

reproduced: yes

## Expected
A 5% white overlay over background `#1c1d20` (CSS/sRGB-space alpha mix) gives about `(39, 40, 43)`:
`28*0.95 + 255*0.05 = 39.35`, `29*0.95 + 12.75 = 40.3`, `32*0.95 + 12.75 = 43.15`.

## Actual
The headless readback center pixel is `(70, 70, 71)` = `0x464647` (test packed value `4605511`), matching linear-light blending:
```
blood failure: assert failed ... (pkg/repro/repro_l_tests.blood:34)
4605511 != 2566187   # actual 0x464647 != expected 0x27282b
```
Cause: `ui.Color.srgb` converts to linear floats, colors are premultiplied and drawn to an sRGB target (`BGRA8UnormSrgb`) with fixed-function `One / OneMinusSrcAlpha` blending, so GPUs blend linear values before the sRGB store encode. This is linear-space compositing, not a premultiplication bug in the shader, but it disagrees with `ui.Color.over_srgb` and CSS/design-tool (sRGB-space) expectations, making translucent fills/borders noticeably brighter.

## Minimal repro
```blood
@derive(Copy, Eq) enum Msg { Nop }
struct App {}
fn draw(_s: App, mut v: ui.View<Msg>) {
    let base = v.style(ui.Style { bg: .Some(ui.Color.from_rgb(0x1c1d20u32, 1.0)) })
    let white05 = v.style(ui.Style { bg: .Some(ui.Color.srgb(255u8, 255u8, 255u8, 0.05)) })
    v.stack("root", ui.Box { w: .Fill, h: .Fill, style: base }, |mut v| {
        v.rect("overlay", ui.Box { w: .Fill, h: .Fill, style: white05 })
    })
}
test "alpha blend" {
    provide { ui.WindowHost } {
        let sh = ui.Window.open(40.0, 20.0, "alpha", ui.tokens.Theme.Dark,
            ui.SurfaceMode.Headless { scale: ui.BackingScale.Retina2x })
        let sc = ui.Scene.new<Msg>(40.0, 20.0)
        sc.invalidate()
        let kind = ui.Scene.step_host_with(mut sc, App {}, mut sh, |s, mut v| draw(s, mut v))
        let _ = ui.Window.present(mut sh, mut sc, kind, false)
        let px: buf<u8> = std.buf.filled<u8>(80u64 * 40u64 * 4u64, 0u8)
        let dst: [u8] = std.buf.slice_mut<u8>(mut px, 0u64, 80u64 * 40u64 * 4u64)
        sh.read_pixels(mut dst)
        let b = (20u64 * 80u64 + 40u64) * 4u64
        let got: u64 = (px[b + 2u64].to_u64() << 16) | (px[b + 1u64].to_u64() << 8) | px[b].to_u64()
        assert got == 0x27282bu64
    }
}
```

## Workaround
For CSS-compatible translucent colors, pre-blend in sRGB with `Color.over_srgb` before encoding opaque colors, or change the target/lookup to blend in encoded space.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
