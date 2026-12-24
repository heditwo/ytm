# `ui.app.Runner` has no image upload/replace API

reproduced: yes

## Expected
An app driving windows through `ui.app.Runner` can upload/replace an image on a window id without extracting the window, e.g. `Runner.upload_image` / `Runner.replace_image`.

## Actual
`Runner` has no such method; compile is refused:
```
[check] rejected dot_call: no method `.upload_image` on `ui.app.Runner<u64, repro.k_tests.Msg>`
at pkg/repro_k/repro_k_tests.blood:14:19
```
`ui.Window.upload_image` exists, but `Runner.with_window` only lends a window inside a closure and `Runner` exposes no image upload helper; apps must nest image uploads inside `with_window` manually.

## Minimal repro
```blood
@derive(Copy, Eq) enum Msg { Nop }
test "Runner uploads an image for an open window" {
    provide { ui.WindowHost } {
        let r = ui.app.Runner.open_headless<u64, Msg>()
        let rgba: Vec<u8> = []
        rgba.push(255u8)
        rgba.push(0u8)
        rgba.push(0u8)
        rgba.push(255u8)
        let img = r.upload_image(ui.app.MAIN, rgba.view_of(), 1u64, 1u64)
        assert !img.is_none()
    }
}
```
Run: `blood test pkg/repro_k/repro_k_tests.blood` -> `dot_call: no method .upload_image`.

## Workaround
Use `r.with_window(id, |mut w| { let img = w.upload_image(...); ... })` and store the returned `ImageId` yourself.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
