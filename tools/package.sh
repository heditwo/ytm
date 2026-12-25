#!/usr/bin/env bash
# Builds ytm and packs the release archive.
#   package.sh [linux|windows]   out/ytm-linux-x86_64.tar.gz or out/ytm-windows-x86_64.zip
# Installed copies look for these names and this content: see "Updates" in docs/architecture.md.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
out=$root/out

package_linux() {
    "$root/tools/build.sh" linux
    local name=ytm-linux-x86_64
    rm -rf "${out:?}/$name" "$out/$name.tar.gz" && mkdir "$out/$name"
    cp "$out/ytm" "$root/README.md" "$root/LICENSE" "$out/$name/"
    "$root/tools/third-party.sh" > "$out/$name/THIRD-PARTY.txt"
    tar -C "$out" --owner=0 --group=0 -czf "$out/$name.tar.gz" "$name"
    rm -rf "${out:?}/$name"
    echo "$out/$name.tar.gz"
}

# download REPO PATTERN FILE: the asset of the newest release, unless the file is there already.
download() {
    [[ -f $deps/$3 ]] || gh release download --repo "$1" --pattern "$2" --output "$deps/$3"
}

package_windows() {
    "$root/tools/build.sh" windows
    deps=${YTM_WIN_DEPS:-$out/windows-deps}
    mkdir -p "$deps"
    download yt-dlp/yt-dlp yt-dlp.exe yt-dlp.exe
    download quickjs-ng/quickjs qjs-windows-x86_64.exe qjs.exe
    if [[ ! -f $deps/libmpv-2.dll ]]; then
        local asset
        asset=$(gh release view --repo zhongfly/mpv-winbuild --json assets \
            --jq '.assets[].name | select(test("^mpv-dev-x86_64-[0-9]"))')
        download zhongfly/mpv-winbuild "$asset" "$asset"
        bsdtar -xf "$deps/$asset" -C "$deps" libmpv-2.dll
    fi

    local stage=$out/ytm-windows-x86_64 zip=$out/ytm-windows-x86_64.zip
    rm -rf "$stage" "$zip" && mkdir "$stage"
    # The updater of every version puts each of these next to ytm.exe, so the zip must stay flat.
    cp "$out/ytm.exe" "$deps/libmpv-2.dll" "$deps/yt-dlp.exe" "$deps/qjs.exe" "$stage/"
    "$root/tools/third-party.sh" | sed 's/$/\r/' > "$stage/THIRD-PARTY.txt"
    printf '%s\r\n' \
        "YouTube Music for Windows" \
        "" \
        "Run ytm.exe." \
        "\`ytm.exe install\` adds a Start menu entry." \
        "\`ytm.exe uninstall\` removes ytm; \`--purge\` also removes your data." > "$stage/README.txt"
    (cd "$stage" && zip -q -9 "$zip" ./*)
    rm -rf "$stage"
    echo "$zip"
}

case ${1:-linux} in
    linux) package_linux ;;
    windows) package_windows ;;
    *) echo "usage: $0 [linux|windows]" >&2; exit 2 ;;
esac
