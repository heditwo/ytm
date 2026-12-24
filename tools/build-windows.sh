#!/usr/bin/env bash
# Cross-compiles ytm for Windows from Linux and packs out/ytm-windows-x86_64.zip.
#   build-windows.sh            build ytm.exe, check its imports, make the zip
#   build-windows.sh --exe      only build ytm.exe and check its imports
#   build-windows.sh --check-c  only compile the Windows C sources with -Werror
# Needs: blood, clang 19+, lld-link, llvm-rc, llvm-readobj, gh, bsdtar, zip, and the Windows SDK in
# ~/.cache/cargo-xwin/xwin (tools/ci-setup.sh windows gets it).
# Variables: XWIN_DIR (SDK), CLANG (compiler), YTM_WIN_ICON (ytm.ico), YTM_WIN_DEPS (mpv, yt-dlp, qjs).
set -euo pipefail

mode=${1:-all}
case "$mode" in all|--exe|--check-c) ;; *) echo "usage: $0 [--exe|--check-c]" >&2; exit 2 ;; esac

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
. "$root/tools/env.sh"
target=x86_64-pc-windows-msvc
out=$root/out
export XWIN_DIR=${XWIN_DIR:-$HOME/.cache/cargo-xwin/xwin}
export YTM_WIN_DEPS=${YTM_WIN_DEPS:-$out/windows-deps}
export BLOOD_CC=$root/tools/cc/windows/clang
export BLOOD_DB=${BLOOD_DB:-$root/.blood/db}
gui=$YTM_WIN_DEPS/gui
mkdir -p "$gui"

if [[ ! -f $XWIN_DIR/sdk/include/um/windows.h && ! -f $XWIN_DIR/sdk/include/um/Windows.h ]]; then
    echo "No Windows SDK in $XWIN_DIR. Run tools/ci-setup.sh windows, or set XWIN_DIR." >&2
    exit 1
fi

strict=(-std=c23 -Wall -Wextra -Wshadow -Werror -DWIN32_LEAN_AND_MEAN -DNOMINMAX -DUNICODE -D_UNICODE -DCOBJMACROS)

if [[ $mode == --check-c ]]; then
    (
        cd "$root/vendor/ui"
        for f in win/*.c; do
            "$BLOOD_CC" --target=$target -fms-runtime-lib=dll "${strict[@]}" -I. -Iwin -Imac -c -o /dev/null "$f"
            echo "ok $f"
        done
    )
    for f in "$root"/tools/windows/*.c "$root"/js/js_shim.c "$root"/system/*.c "$root"/app/win_shim.c "$root"/player/mpv_shim.c "$root"/mpris/smtc_shim.c; do
        [[ -f $f ]] || continue
        "$BLOOD_CC" --target=$target -fms-runtime-lib=dll "${strict[@]}" -I"$root/player/win" -c -o /dev/null "$f"
        echo "ok ${f#"$root"/}"
    done
    exit 0
fi

# libmpv: the newest x86_64 dev build from zhongfly/mpv-winbuild. player/mpv_shim.c loads it at run time.
if [[ ! -f $YTM_WIN_DEPS/libmpv-2.dll ]]; then
    tag=$(gh release view --repo zhongfly/mpv-winbuild --json tagName --jq .tagName)
    asset=$(gh release view "$tag" --repo zhongfly/mpv-winbuild --json assets \
        --jq '.assets[].name | select(test("^mpv-dev-x86_64-[0-9]"))')
    gh release download "$tag" --repo zhongfly/mpv-winbuild --pattern "$asset" --dir "$YTM_WIN_DEPS" --clobber
    bsdtar -xf "$YTM_WIN_DEPS/$asset" -C "$YTM_WIN_DEPS"
fi
if [[ ! -f $YTM_WIN_DEPS/yt-dlp.exe ]]; then
    gh release download --repo yt-dlp/yt-dlp --pattern yt-dlp.exe --dir "$YTM_WIN_DEPS" --clobber
fi
if [[ ! -f $YTM_WIN_DEPS/qjs.exe ]]; then
    gh release download --repo quickjs-ng/quickjs --pattern qjs-windows-x86_64.exe --dir "$YTM_WIN_DEPS" --clobber
    mv "$YTM_WIN_DEPS/qjs-windows-x86_64.exe" "$YTM_WIN_DEPS/qjs.exe"
fi

icon=${YTM_WIN_ICON:-$root/assets/icon/ytm.ico}
cp "$icon" "$gui/ytm.ico"
cp "$root/tools/windows/ytm.rc" "$gui/ytm.rc"
(cd "$gui" && llvm-rc /nologo /fo ytm.res ytm.rc)
for f in entry half; do
    "$BLOOD_CC" --target=$target -fms-runtime-lib=dll "${strict[@]}" -O2 -c -o "$gui/$f.obj" "$root/tools/windows/$f.c"
done

[[ -d $root/.blood/pkgs ]] || (cd "$root" && blood pkg fetch)
# Blood can't see changes to these objects or the icon, so make it link again.
rm -f "$out/ytm.exe"
(cd "$root/app" && YTM_WIN_GUI_DIR=$gui blood build --target $target -o ../out/ytm.exe)

# Every DLL must come with Windows 10 or be in the zip.
allowed=' advapi32 bcrypt combase crypt32 d3d12 dcomp dwmapi dwrite dxgi gdi32 imm32 kernel32 ntdll ole32 oleaut32 propsys runtimeobject shell32 shlwapi uiautomationcore user32 winhttp ws2_32 '
bad=0
while read -r dll; do
    name=${dll,,}; name=${name%.dll}
    case "$name" in api-ms-win-*) continue ;; esac
    [[ $allowed == *" $name "* ]] || { echo "unexpected DLL import: $dll" >&2; bad=1; }
done < <(llvm-readobj --coff-imports "$out/ytm.exe" | awk '/^  Name:/ { print $2 }')
[[ $bad == 0 ]]
echo "$out/ytm.exe"
[[ $mode == all ]] || exit 0

stage=$YTM_WIN_DEPS/ytm
zip=$out/ytm-windows-x86_64.zip
rm -rf "$stage" "$zip" && mkdir -p "$stage"
# The updater of every version puts each of these next to ytm.exe, so the zip must stay flat.
cp "$out/ytm.exe" "$YTM_WIN_DEPS/libmpv-2.dll" "$YTM_WIN_DEPS/yt-dlp.exe" "$YTM_WIN_DEPS/qjs.exe" "$stage/"
"$root/tools/third-party.sh" | sed 's/$/\r/' > "$stage/THIRD-PARTY.txt"
printf '%s\r\n' \
    "YouTube Music for Windows" \
    "" \
    "Run ytm.exe." \
    "\`ytm.exe install\` adds a Start menu entry." \
    "\`ytm.exe uninstall\` removes ytm; \`--purge\` also removes your data." > "$stage/README.txt"
(cd "$stage" && zip -q -9 "$zip" ./*)
echo "$zip"
