#!/usr/bin/env bash
# Checks what the tests do not.
#   check.sh           every package compiles; vendor/ is upstream with our patches
#   check.sh windows   the Windows C code compiles without warnings
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
. "$root/tools/env.sh"
export BLOOD_DB=${BLOOD_DB:-$root/.blood/db}

case ${1:-} in
    "")
        cd "$root"
        [[ -d .blood/pkgs ]] || blood pkg fetch
        blood check
        tools/vendor.sh check ;;
    windows)
        . "$root/tools/windows/env.sh"
        cd "$root/vendor/ui"
        for f in win/*.c; do
            compile_windows_c -I. -Iwin -Imac -o /dev/null "$f"
            echo "ok $f"
        done
        cd "$root"
        for f in $(git ls-files '*/windows/*.c') js/js_shim.c player/mpv_shim.c; do
            compile_windows_c -Iplayer/win -o /dev/null "$f"
            echo "ok $f"
        done ;;
    *) echo "usage: $0 [windows]" >&2; exit 2 ;;
esac