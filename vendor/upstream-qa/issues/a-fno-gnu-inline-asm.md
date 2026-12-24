# External package C sources get `-fno-gnu-inline-asm`, breaking pkg/ui Linux `.deplibs` inline asm

reproduced: yes

## Expected
An app that depends on the external Blood package `ui` (`Dep { name: "ui", source: .Blood }`, the pristine fetched pkg/ui) builds on Linux. pkg/ui emits its ELF `.deplibs` library records (wayland-client, xkbcommon, xcb, wgpu_native, ...) with a `__asm__` macro in `linux/ui_linux.h`.

## Actual
`blood build app.main -o out` fails while compiling the external package's C sources:

```
error: native link failed for app.main -> out
.../.blood/pkgs/84fe0229.../linux/shell_linux.c: clang exited 1
.../linux/shell_linux.c:12:1: error: GNU-style inline assembly is disabled
   12 | UI_LINUX_DEP_LIB("wayland-client");
      | ^
.../linux/ui_linux.h:75:6: note: expanded from macro 'UI_LINUX_DEP_LIB'
   75 |      __asm__(".section .deplibs,\"MS\",%0x6fff4c04,1\n.asciz \"" lib "\"\n.previous")
      |      ^
```

Captured compiler argv (LD_PRELOAD exec hook) shows Blood appends three flags to the external source:

```
clang-23 -E ... -I.../pkgs/84fe0229.../linux -march=x86-64-v3 -fno-gnu-inline-asm -fno-asm-blocks -fno-autolink -- .../pkgs/84fe0229.../linux/shell_linux.c
```

Cause: Blood hardens external packages in `compiler/emit/native/compile.blood` (`NATIVE_EXTERNAL_NO_ASM_FLAGS` / `native_with_external_no_asm`, driven by `NativeSource.external = unit.is_external`) to stop inline asm `.incbin`/autolink escaping the package. That policy rejects upstream pkg/ui's own ELF `.deplibs` asm on Linux. It is not about `BLOOD_CC` or compiler discovery: the same app with `ui` as a local workspace member (`is_external == false`) compiles without those flags; the external `.Blood` package gets them.

## Minimal repro
`workspace.blood`:
```blood
Workspace { members: ["pkg/app"] }
```
`pkg/app/package.blood`:
```blood
Package {
    name: "app"
    caps: []
    entry: "app.main"
    deps: [
        Dep { name: "ui", source: .Blood, allow_ffi: true, allow_callbacks: ["blood_ui_live_relayout_cb"] },
    ]
}
```
`pkg/app/app.blood`:
```blood
namespace app

pub fn main() -> u8 {
    provide { ui.WindowHost } {
        let sh = ui.Window.open(64.0, 64.0, "a", .Dark, .Headless {})
        if sh.is_open() { sh.close() }
        0u8
    }
}
```
Run with wgpu headers findable (as in the original run; e.g. installed under `~/.local/opt/wgpu-native`):
```sh
export CPATH="$HOME/.local/opt/wgpu-native/include"
export LIBRARY_PATH="$HOME/.local/opt/wgpu-native/lib"
export BLOOD_DB=/tmp/fresh-db
env -u BLOOD_CC blood pkg lock --offline
env -u BLOOD_CC blood build app.main -o out
```
Fails at `linux/shell_linux.c:12` as above. A control app with `ui` copied as a workspace member builds under the same `env -u BLOOD_CC`, fresh `BLOOD_DB`, and `CPATH`.

## Workaround
Use a local workspace copy of pkg/ui (vendored `ui*` packages, `is_external == false`) as ytm does, and/or a compiler wrapper named `clang` that drops `-fno-gnu-inline-asm`; alternatively have Blood exempt/allowlist the ELF `.deplibs` macro or provide a manifest opt-in for trusted external packages.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
