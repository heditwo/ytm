# External package C flags cannot include headers outside the package root

reproduced: yes

## Expected
An external package can point its C build at headers installed anywhere on the host (for example `$HOME/.local/opt/wgpu-native/include`), or `pkg/ui` can use wgpu-native installed under `~/.local` rather than `/usr/local`.

## Actual
Blood rejects absolute `-I` paths in `c_flags`:
```
error: pkg/package.blood: 9:23: '-I/home/hedi/.local/opt/wgpu-native/include' is not allowed in 'c_flags': a path stays inside its package, and a flag is a language, macro, warning, optimisation or system-dir flag
```
With only the system dir `-I/usr/local/include` (what `pkg/ui`'s manifest uses), the build fails:
```
fatal error: 'webgpu/webgpu.h' file not found
```
So wgpu-native headers must be copied under `/usr/local/include` (or into the package itself). The headers in `~/.local/opt/wgpu-native/include` are invisible.

## Minimal repro
`package.blood`:
```blood
Package {
    name: "repro_b"
    caps: []
    entry: "repro_b.main"
    ffi: .Some { value: Ffi {
        symbols: ["wgpu*"]
        linux: Link {
            c_sources: ["use_wgpu.c"]
            c_flags: ["-I/home/hedi/.local/opt/wgpu-native/include"]
            libs: ["wgpu_native"]
            ld_flags: ["-L/home/hedi/.local/opt/wgpu-native/lib", "-Wl,-rpath,/home/hedi/.local/opt/wgpu-native/lib"]
        }
    } }
}
```
`use_wgpu.c`:
```c
#include <webgpu/webgpu.h>
#include <webgpu/wgpu.h>
int32_t repro_b_probe(void) { WGPUInstanceDescriptor d = {0}; (void)d; return 1; }
```
`blood build pkg` -> error above. Replacing `c_flags` with `["-I/usr/local/include"]` -> `webgpu/webgpu.h file not found`.

## Workaround
Copy the headers into the package tree (the vendored `pkg/ui` adds `linux/third_party/webgpu/` and uses its existing `include_dirs`) and add `-L`/`-rpath` for the library through a compiler wrapper or system install under `/usr/local`.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
