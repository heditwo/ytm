# BLOOD_CC wrapper must be named `clang`, or test links fail with TLS `__blood_heap_allocs` mismatch

reproduced: yes

## Expected
Setting `BLOOD_CC` to a wrapper script that forwards to clang links Blood test binaries normally.

## Actual
If the wrapper is not named `clang` (e.g. `ccwrap`), `blood test` refuses at the link step:
```
[link] rejected emit: link exit 1: /usr/bin/ld: __blood_heap_allocs: TLS definition in .../o8bf...o section .tbss.__blood_heap_allocs mismatches non-TLS reference in .../libblood_std-...a(fn_47.o)
/usr/bin/ld: ...: error adding symbols: bad value
clang: error: linker command failed with exit code 1
```
Renaming the identical wrapper to `clang` makes the same test pass (1/1). Blood picks linker/TLS flags from the compiler file name.

## Minimal repro
`pkg/ccwrap`:
```sh
#!/bin/sh
exec /usr/bin/clang "$@"
```
`pkg/package.blood`:
```blood
Package { name: "repro_c", caps: [] }
```
`pkg/repro_c_tests.blood`:
```blood
namespace repro_c
test "simple arithmetic" { assert 1u64 + 1u64 == 2u64 }
```
`BLOOD_CC=$PWD/pkg/ccwrap blood test pkg` -> linker TLS mismatch. With `cp pkg/ccwrap pkg/clang; BLOOD_CC=$PWD/pkg/clang blood test pkg` -> `passed=1 failed=0 refused=0`.

## Workaround
Name the `BLOOD_CC` executable `clang` (as `tools/cc/clang` does).

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
