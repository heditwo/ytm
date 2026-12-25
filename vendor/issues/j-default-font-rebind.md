# Default font slots (`FACE_REGULAR`..`FACE_TABULAR_MONO`) cannot be rebound on Linux

reproduced: yes

## Expected
`Window.font(ui.FACE_REGULAR, "DejaVu Sans", 0)` rebinds the default body/UI face for the window and returns `true`.

## Actual
It returns `false` on Linux. The test assertion fails:
```
assert failed in repro:repro.j_tests.system font slots can be rebound with Window.font on Linux (pkg/repro/repro_j_tests.blood:9)
```
`text_linux.c` rejects faces below `UI_FACE_USER` (16):
```c
if (!t || face < UI_FACE_USER || face >= UI_FACE_SLOTS || !spec || ...) return false;
```
Only app slots `FACE_USER+` can be registered; the default system slots used by `Font.body()` and the toolkit stay fixed.

## Minimal repro
```blood
test "system font slots can be rebound with Window.font on Linux" {
    provide { ui.WindowHost } {
        let sh = ui.Window.open(80.0, 40.0, "font", ui.tokens.Theme.Dark,
            ui.SurfaceMode.Headless {})
        assert sh.is_open()
        let ok = sh.font(ui.FACE_REGULAR, "DejaVu Sans", 0u8)
        sh.close()
        assert ok
    }
}
```
Run: `blood test pkg/repro/repro_j_tests.blood` -> `assert ok` fails.

## Workaround
Use `ui.FACE_USER + n` slots explicitly in every `ui.Font`, or patch `Window.font` to remap system slots to reserved `FACE_USER` slots.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
