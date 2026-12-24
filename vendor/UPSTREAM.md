# Vendored pkg/ui

Copies of Blood 0.0.19 packages. Pristine sources: ~/.cache/blood/pkgs/<hash>/.

|Package|Hash prefix|
|---|---|
|ui|84fe0229|
|ui.app|2572ee59|
|ui.authority|1a0e489c|
|ui.handoff|0273c0c0|
|ui.render_plan|21916f81|
|ui.tokens|db5ea654|
|ui.doc|fab43faf|

Build-only changes: manifests (local deps, no `batches`, no library search path), `*_tests.blood` removed, wgpu headers in `ui/linux/third_party/webgpu/`.
Fonts: `ui/fonts/` has Rune's Inter and IBM Plex Mono files with their OFL licenses. `patches/core-builtin-fonts.patch` needs them; a text patch cannot contain them.
Fixes: one patch per fix in `patches/`, made with `diff -ruN` against the pristine copy.
