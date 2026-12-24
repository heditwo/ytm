#!/usr/bin/env bash
# Builds ytm for Linux and packs out/ytm-linux-x86_64.tar.gz.
#   build-linux.sh          build, check the binary, make the archive
#   build-linux.sh --exe    only build out/ytm and check it
# Needs: blood, clang 19+, lld, wgpu-native (tools/ci-setup.sh gets them on Ubuntu 24.04).
set -euo pipefail

mode=${1:-all}
case "$mode" in all | --exe) ;; *) echo "usage: $0 [--exe]" >&2; exit 2 ;; esac

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
. "$root/tools/env.sh"
export BLOOD_DB=${BLOOD_DB:-$root/.blood/db}
out=$root/out
mkdir -p "$out"
[[ -d $root/.blood/pkgs ]] || (cd "$root" && blood pkg fetch)
(cd "$root/app" && blood build -o ../out/ytm)

# The updater replaces only the ytm file, so it may need system libraries and nothing else.
allowed=' libm.so.6 libc.so.6 libdl.so.2 libpthread.so.0 libgcc_s.so.1 ld-linux-x86-64.so.2 libmpv.so.2 libdbus-1.so.3 libwayland-client.so.0 libxkbcommon.so.0 libxcb.so.1 libxcb-randr.so.0 libharfbuzz.so.0 libfontconfig.so.1 libfreetype.so.6 '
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
[[ $mode == all ]] || exit 0

stage=ytm-linux-x86_64
rm -rf "${out:?}/$stage" "$out/$stage.tar.gz" && mkdir "$out/$stage"
cp "$out/ytm" "$root/README.md" "$root/LICENSE" "$out/$stage/"
"$root/tools/third-party.sh" > "$out/$stage/THIRD-PARTY.txt"
tar -C "$out" --owner=0 --group=0 -czf "$out/$stage.tar.gz" "$stage"
rm -rf "${out:?}/$stage"
echo "$out/$stage.tar.gz"