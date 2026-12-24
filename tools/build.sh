#!/usr/bin/env bash
# Builds out/ytm or, from Linux, out/ytm.exe, and checks the libraries it needs.
#   build.sh [linux|windows]
# Needs what tools/setup.sh installs.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
. "$root/tools/env.sh"
export BLOOD_DB=${BLOOD_DB:-$root/.blood/db}
out=$root/out
mkdir -p "$out"
[[ -d $root/.blood/pkgs ]] || (cd "$root" && blood pkg fetch)

build_linux() {
    (cd "$root/app" && blood build -o ../out/ytm)

    # The updater replaces only the ytm file, so it may need system libraries and nothing else.
    local allowed=' libm.so.6 libc.so.6 libdl.so.2 libpthread.so.0 libgcc_s.so.1 ld-linux-x86-64.so.2 libmpv.so.2 libdbus-1.so.3 libwayland-client.so.0 libxkbcommon.so.0 libxcb.so.1 libxcb-randr.so.0 libharfbuzz.so.0 libfontconfig.so.1 libfreetype.so.6 '
    local dynamic lib version
    dynamic=$(readelf -d "$out/ytm")
    if grep -E 'R(UN)?PATH' <<< "$dynamic"; then
        echo "out/ytm has a library search path" >&2
        exit 1
    fi
    while read -r lib; do
        [[ $allowed == *" $lib "* ]] || { echo "unexpected library: $lib" >&2; exit 1; }
    done < <(sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p' <<< "$dynamic")
    version=$("$root/tools/version.sh")
    [[ $("$out/ytm" --version) == "ytm $version" ]] || { echo "out/ytm does not report version $version" >&2; exit 1; }
    echo "$out/ytm"
}

build_windows() {
    . "$root/tools/windows/env.sh"
    export YTM_WIN_GUI_DIR=$out/windows-gui
    mkdir -p "$YTM_WIN_GUI_DIR"
    cp "$root/assets/icon/ytm.ico" "$root/tools/windows/ytm.rc" "$YTM_WIN_GUI_DIR/"
    (cd "$YTM_WIN_GUI_DIR" && llvm-rc /nologo /fo ytm.res ytm.rc)
    local f
    for f in entry half; do
        compile_windows_c -O2 -o "$YTM_WIN_GUI_DIR/$f.obj" "$root/tools/windows/$f.c"
    done

    # Blood can't see changes to these objects or the icon, so make it link again.
    rm -f "$out/ytm.exe"
    (cd "$root/app" && blood build --target "$windows_target" -o ../out/ytm.exe)

    # Every DLL must come with Windows 10 or be in the zip.
    local allowed=' advapi32 bcrypt combase crypt32 d3d12 dcomp dwmapi dwrite dxgi gdi32 imm32 kernel32 ntdll ole32 oleaut32 propsys runtimeobject shell32 shlwapi uiautomationcore user32 winhttp ws2_32 '
    local dll name
    while read -r dll; do
        name=${dll,,}; name=${name%.dll}
        [[ $name == api-ms-win-* || $allowed == *" $name "* ]] || { echo "unexpected DLL import: $dll" >&2; exit 1; }
    done < <(llvm-readobj --coff-imports "$out/ytm.exe" | awk '/^  Name:/ { print $2 }')
    echo "$out/ytm.exe"
}

case ${1:-linux} in
    linux) build_linux ;;
    windows) build_windows ;;
    *) echo "usage: $0 [linux|windows]" >&2; exit 2 ;;
esac
