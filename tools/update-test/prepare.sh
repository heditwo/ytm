#!/usr/bin/env bash
# Collects the packages that run-test.sh updates from and to.
#
# Usage: scripts/test-update/prepare-packages.sh <old version> <new version> [new zip]
#   e.g. prepare-packages.sh 0.1.2 0.2.0
#
# The old version is the published release. The new one is a local build, by default
# out/ytm-windows-x86_64.zip. Build it with that version (tools/version.sh 0.2.0), or the updated
# app sees the test release as newer than itself and installs it again.
#
# Output: $OUTDIR/v<version>/ with the zip and a .sha256 file for each file in it.
# Env: OUTDIR (default ~/Work/worktrees/ytm/update-test-out)
set -euo pipefail

[[ $# -ge 2 ]] || { echo "usage: $0 <old version> <new version> [new zip]" >&2; exit 2; }
root=$(cd "$(dirname "$0")/../.." && pwd)
outdir=${OUTDIR:-$HOME/Work/worktrees/ytm/update-test-out}
old=$1
new=$2
newzip=${3:-$root/out/ytm-windows-x86_64.zip}
name=ytm-windows-x86_64.zip

rm -rf "$outdir/v$old" "$outdir/v$new"
mkdir -p "$outdir/v$old" "$outdir/v$new"
gh release download "v$old" --repo heditwo/ytm --pattern "$name" --pattern SHA256SUMS --dir "$outdir/v$old"
(cd "$outdir/v$old" && sha256sum -c --ignore-missing --quiet SHA256SUMS && rm SHA256SUMS)
cp "$newzip" "$outdir/v$new/$name"
for dir in "$outdir/v$old" "$outdir/v$new"; do
    unzip -Z1 "$dir/$name" | while read -r file; do
        unzip -p "$dir/$name" "$file" | sha256sum | cut -d' ' -f1 > "$dir/$file.sha256"
    done
    sha256sum "$dir/$name" | cut -d' ' -f1 > "$dir/zip.sha256"
    echo "$dir: $(unzip -Z1 "$dir/$name" | tr '\n' ' ')"
done