# Linux wgpu does not clip images to rounded corners

reproduced: yes

## Expected
An image styled with `radius: 24.0, corners: .Rounded, clip_children: true` (or inside a rounded clipping container) is masked to the rounded rectangle; corner pixels show the dark background.

## Actual
Corners are not masked; the image fills the full square. Readback assertions fail:
```
assert failed in repro:repro.g_tests.rounded image corners are clipped on Linux headless wgpu (pkg/repro/repro_g_tests.blood:52)
```
The corner at (2,2) is the red image `(230,40,40)` instead of the background `(20,20,20)`; center passes. The encoder only applied the inherited clip radii and did not intersect the image's own radii into the image clip.

## Minimal repro
Headless render 80x80@2x of:
```blood
v.col("root", ui.Box { w: .Fill, h: .Fill, style: bg20 }, |mut v| {
    let st = v.style(ui.Style { radius: 24.0, corners: .Rounded, clip_children: true })
    v.image_styled("img", ui.Size { w: 80.0, h: 80.0 }, image64x64, st)
})
```
Upload a 64x64 opaque red image with `Window.upload_image`, `Window.present`, then `sh.read_pixels`. Check `is_red(center)`, `is_dark(2,2)`, `is_dark(157,157)`: center passes, corners fail.

## Workaround
Pre-mask images (bake rounded corners into the artwork) or draw an overlay frame; the Linux backend has no rounded per-image clip.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
