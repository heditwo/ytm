# No ellipsis API on text/labels (`View.text_fit` / `label_fit` missing)

reproduced: yes

## Expected
A single-line label can be constrained to a maximum width and truncated with a trailing ellipsis, with the text content itself shortened to fit (and measurement cached).

## Actual
There is no fit/ellipsis API on `ui.View`. `v.text_fit("long", "abcdefghij", st, 30.0)` is refused:
```
[check] rejected dot_call: text_fit (pkg/repro/repro_i_tests.blood:16:5)
```
`v.label` is Hug-sized and expands/clips rather than ellipsizing; fixed-width `text_box` relies on renderer-specific overflow handling and does not shorten the declared text (a11y/layout still see the full string, and no host-independent fit API exists).

## Minimal repro
```blood
test "text_fit truncates with an ellipsis to max width" {
    let v = ui.View.empty<u64>(320.0, 40.0)
    let st = v.style(ui.Style.plain())
    v.text_fit("long", "abcdefghij", st, 30.0)
    v.finish_build()
    let .Some(ix) = v.decl.find(ui.key("long")) else { assert false; return }
    let at = v.decl.text_at[ix].to_u64()
    let len = v.decl.text_len[ix].to_u64()
    let bytes = v.decl.bytes.view_of()[at..at + len]
    assert std.bytes.eq(bytes, std.bytes.of_str("ab…").view_of())
}
```
Run: `blood test pkg/repro/repro_i_tests.blood` -> `dot_call: text_fit`.

## Workaround
Caller-side manual fitting with `View.measure_text` + substring cutting; renderer-specific clipping otherwise.

## Environment
Blood 0.0.19 (#5e13f0cd), Arch Linux x86_64, clang 23.1.3, wgpu-native v29.0.1.1
