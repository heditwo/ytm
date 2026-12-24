# No line-height control on `ui.Font` (fixed host metrics give 15 pt line box at 13 pt)

reproduced: yes

## Expected
`ui.Font` exposes a line-height/leading control (or a 1.25× default) so multiline/row layouts can place glyphs consistently; e.g. a 13 pt body line box of `1.25 * 13 = 16.25 pt`.

## Actual
Adding `line_height` to `ui.Font` is refused:
```
[check] rejected extra_struct_field: line_height (pkg/repro_m/repro_m_tests.blood:4:48)
```
Measured host metrics for 13 pt `FACE_REGULAR` return `line_h() == 15.0 pt` (not 16.25):
```
assert failed in repro:repro.metrics_tests.13 pt body metrics line box (pkg/repro/repro_metrics_tests.blood:8)
1.50000000e+01 != 1.62500000e+01
```
`ui.Font` only has `scale`, `face`, `size_pt`, `align`, `explicit_face`; line box height comes solely from host ascent+descent+leading. There is no per-font line height, so glyph baselines sit 2–4 pt lower than common 1.25× line boxes in dense rows and cannot be adjusted without changing font size.

## Minimal repro
Compile check:
```blood
test "ui.Font exposes a line height control" {
    let f = ui.Font { scale: 1.0, line_height: 1.25 }
    assert f.scale == 1.0
}
```
Metric check:
```blood
test "13 pt body metrics line box" {
    provide { ui.WindowHost } {
        let sh = ui.Window.open(80.0, 40.0, "m", ui.tokens.Theme.Dark,
            ui.SurfaceMode.Headless {})
        let .Some(m) = ui.Window.font_metrics(sh, 13.0, ui.FACE_REGULAR) else {
            assert false
            return
        }
        sh.close()
        assert m.line_h() == 16.25
    }
}
```
Run: `blood test pkg/repro_m/repro_m_tests.blood` -> `extra_struct_field: line_height`;
`blood test pkg/repro/repro_metrics_tests.blood` -> `15.0 != 16.25`.

## Workaround
Pad rows manually around measured `FontMetrics` (`ascent/descent/leading`); no per-font override exists.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
