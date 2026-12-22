#!/usr/bin/env bash
# Cross-compiles ytm for Windows from Linux and packages it with its runtime files:
#   dist/ytm-windows-x86_64.zip  →  ytm.exe, libmpv-2.dll, yt-dlp.exe, qjs.exe, README.txt
#
# Needs: rustup with the x86_64-pc-windows-msvc target, cargo-xwin, gh, bsdtar, llvm-readobj,
# llvm-dlltool and zip. ytm uses helpers from its own folder first, so the zip needs nothing
# installed.
set -euo pipefail

target=x86_64-pc-windows-msvc
root=$(cd "$(dirname "$0")/.." && pwd)
work=$root/target/windows-deps
dist=$root/dist
mkdir -p "$work" "$dist"

# libmpv: the newest x86_64 dev build from zhongfly/mpv-winbuild. MSVC links against an import
# library, which mpv does not ship, so make one from the DLL's exports.
if [[ ! -f $work/libmpv-2.dll ]]; then
    tag=$(gh release view --repo zhongfly/mpv-winbuild --json tagName --jq .tagName)
    asset=$(gh release view "$tag" --repo zhongfly/mpv-winbuild --json assets \
        --jq '.assets[].name | select(test("^mpv-dev-x86_64-[0-9]"))')
    gh release download "$tag" --repo zhongfly/mpv-winbuild --pattern "$asset" --dir "$work" --clobber
    bsdtar -xf "$work/$asset" -C "$work"
fi
{
    echo "LIBRARY libmpv-2.dll"
    echo "EXPORTS"
    llvm-readobj --coff-exports "$work/libmpv-2.dll" | awk '/Name: mpv_/ { print $2 }'
} > "$work/mpv.def"
llvm-dlltool -m i386:x86-64 -d "$work/mpv.def" -l "$work/mpv.lib"

if [[ ! -f $work/yt-dlp.exe ]]; then
    gh release download --repo yt-dlp/yt-dlp --pattern yt-dlp.exe --dir "$work" --clobber
fi

# ytm preprocesses YouTube's player once per player version with quickjs-ng's qjs.
if [[ ! -f $work/qjs.exe ]]; then
    gh release download --repo quickjs-ng/quickjs --pattern qjs-windows-x86_64.exe --dir "$work" --clobber
    mv "$work/qjs-windows-x86_64.exe" "$work/qjs.exe"
fi

(cd "$root" && MPV_LIB_DIR=$work cargo xwin build --release --target "$target")

stage=$work/ytm
rm -rf "$stage" && mkdir -p "$stage"
cp "$root/target/$target/release/ytm.exe" "$work/libmpv-2.dll" "$work/yt-dlp.exe" "$work/qjs.exe" "$stage/"
printf '%s\r\n' \
    "YouTube Music for Windows" \
    "" \
    "Run ytm.exe, or \`ytm.exe install\` to add it to the Start menu." \
    "" \
    "To uninstall, run \`ytm.exe uninstall\` in a terminal. Add \`--purge\` to" \
    "also remove your saved data." > "$stage/README.txt"
rm -f "$dist/ytm-windows-x86_64.zip"
(cd "$stage" && zip -q -9 "$dist/ytm-windows-x86_64.zip" ./*)
echo "$dist/ytm-windows-x86_64.zip"
