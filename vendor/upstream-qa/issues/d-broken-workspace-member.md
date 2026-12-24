# A syntax-broken workspace member blocks check/test of unrelated members

reproduced: yes

## Expected
`blood check good` and `blood test good` succeed for a valid member even if another workspace member does not parse.

## Actual
With root `workspace.blood { members: ["good", "bad"] }` and a syntax error in `bad/bad.blood`, both targeted commands fail while loading the workspace:
```
[load] rejected syntax_error: expected an unescaped identifier (1 to 128 bytes) (bad/bad.blood) at bad/bad.blood:3:16
```
`blood test good` returns `refused=1`; `blood check good` fails. (A type error in `bad`, e.g. `-> u64 { "x" }`, does not block the targeted good check/test; a parse error does.)

## Minimal repro
`workspace.blood`:
```blood
Workspace { members: ["good", "bad"] }
```
`good/package.blood`: `Package { name: "good", caps: [] }`
`good/package_tests.blood`:
```blood
namespace good
test "good member test passes" { assert 1u64 + 1u64 == 2u64 }
```
`bad/package.blood`: `Package { name: "bad", caps: [] }`
`bad/bad.blood`:
```blood
namespace bad
pub fn broken( -> u64 { 1 }
```
Run: `blood check good` or `blood test good` -> refused by `bad/bad.blood`.

## Workaround
Fix or temporarily remove the broken member (or run in a workspace that does not include it).

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
