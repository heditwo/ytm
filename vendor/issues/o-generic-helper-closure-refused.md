# Closure literal passed to a generic helper whose callback parameter is a generic type is refused as "second-class closure"

reproduced: yes

## Expected
A closure literal passed directly to a generic helper in another package compiles when the callback parameter is a type parameter (or the compiler infers it as a closure), at least in a two-package workspace.

## Actual
`lib.call_generic<T, R, F>(value: T, f: F) -> R` called with `{ v => v + 1u64 }` is refused:
```
[check] unsupported closure: a closure is second-class: pass a closure literal directly as a call argument
(such as `{ x => my_fn(x) }` ...) rather than storing a closure or passing a generic/effectful/fallible
named `fn` directly ... (app_tests.closure literal passed to generic helper from another package) at
app/app_tests.blood:4:42
```
The closure literal is passed directly at a call site, so the diagnostic is confusing. Using an explicit closure parameter type `T -> R` in the helper (instead of generic `F`) compiles. The same refusal occurs when helper and caller are in one package; the two-package layout is the minimal repro requested.

## Minimal repro
`workspace.blood`:
```blood
Workspace { members: ["lib", "app"] }
```
`lib/package.blood`: `Package { name: "lib", caps: [] }`
`lib/lib.blood`:
```blood
namespace lib
pub fn call_generic<T, R, F>(value: T, f: F) -> R {
    f(value)
}
```
`app/package.blood`:
```blood
Package { name: "app", caps: [], deps: [Dep { name: "lib" }] }
```
`app/app_tests.blood`:
```blood
namespace app_tests
test "closure literal passed to generic helper from another package" {
    let x: u64 = lib.call_generic(41u64, { v => v + 1u64 })
    assert x == 42u64
}
```
Run: `blood test app` -> `unsupported closure: a closure is second-class ...`.
Changing `lib.lib` to `pub fn apply<T, R>(value: T, f: T -> R) -> R` makes it compile/pass.

## Workaround
Type the callback parameter as a closure type (`T -> R`, `(mut T) -> ()`, etc.) instead of a bare generic `F`; or avoid generic helper abstraction for callbacks.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
