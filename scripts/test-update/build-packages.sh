#!/usr/bin/env bash
# Builds Windows packages with chosen versions from a scratch copy of the current
# working tree, without changing the main checkout.
#
# Usage: scripts/test-update/build-packages.sh <version> [<version> ...]
#   e.g. build-packages.sh 0.0.9 0.2.0
#
# Output: $OUTDIR/v<version>/ytm-windows-x86_64.zip, ytm.exe.sha256, zip.sha256,
#         and $OUTDIR/build-v<version>.log
# Env: OUTDIR (default ~/Work/worktrees/ytm/update-test-out)
#      YTM_TEST_WORKTREE (default ~/Work/worktrees/ytm/update-test)
set -euo pipefail

if [[ $# -lt 1 ]]; then
    echo "usage: $0 <version> [<version> ...]" >&2
    exit 2
fi

root=$(cd "$(dirname "$0")/../.." && pwd)
worktree=${YTM_TEST_WORKTREE:-$HOME/Work/worktrees/ytm/update-test}
outdir=${OUTDIR:-$HOME/Work/worktrees/ytm/update-test-out}
branch=update-test

mkdir -p "$(dirname "$worktree")" "$outdir"

if [[ ! -e $worktree/.git ]]; then
    if git -C "$root" show-ref --verify --quiet "refs/heads/$branch"; then
        git -C "$root" worktree add "$worktree" "$branch"
    else
        git -C "$root" worktree add -b "$branch" "$worktree" HEAD
    fi
fi

# Sync the working tree (including uncommitted changes from the other agents).
rsync -a --delete \
    --exclude .git --exclude target --exclude dist --exclude 'scripts/test-update/out' \
    "$root"/ "$worktree"/

# Reuse the runtime files downloaded by the main tree's packaging script.
mkdir -p "$worktree/target/windows-deps"
for f in libmpv-2.dll yt-dlp.exe qjs.exe; do
    if [[ ! -f $worktree/target/windows-deps/$f ]]; then
        cp -a "$root/target/windows-deps/$f" "$worktree/target/windows-deps/$f"
    fi
done

# Seed the Windows release target dir on first use so dependencies are compiled
# only once for all versions and are not shared with the main tree's build.
release_dir="$worktree/target/x86_64-pc-windows-msvc/release"
if [[ ! -d $release_dir ]]; then
    mkdir -p "$release_dir"
    if [[ -d $root/target/x86_64-pc-windows-msvc/release ]]; then
        cp -a "$root/target/x86_64-pc-windows-msvc/release/." "$release_dir/"
    fi
fi

for ver in "$@"; do
    [[ $ver =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "bad version: $ver" >&2; exit 2; }
    echo "== building $ver =="
    sed -i -E "/^\[workspace.package\]/,/^\[/ s/^version *= *\"[^\"]*\"/version = \"$ver\"/" "$worktree/Cargo.toml"
    grep -A2 '^\[workspace.package\]' "$worktree/Cargo.toml" | tail -2
    rm -f "$worktree/dist/ytm-windows-x86_64.zip"
    log="$outdir/build-v$ver.log"
    (
        cd "$worktree"
        mise x rust@1.100.1 -- ./scripts/package-windows.sh
    ) > "$log" 2>&1 || {
        echo "build $ver failed, see $log" >&2
        tail -30 "$log" >&2
        exit 1
    }
    vdir="$outdir/v$ver"
    mkdir -p "$vdir"
    cp "$worktree/dist/ytm-windows-x86_64.zip" "$vdir/ytm-windows-x86_64.zip"
    sha256sum "$vdir/ytm-windows-x86_64.zip" | awk '{print $1}' > "$vdir/zip.sha256"
    unzip -p "$vdir/ytm-windows-x86_64.zip" ytm.exe | sha256sum | awk '{print $1}' > "$vdir/ytm.exe.sha256"
    for f in libmpv-2.dll yt-dlp.exe qjs.exe README.txt; do
        unzip -p "$vdir/ytm-windows-x86_64.zip" "$f" | sha256sum | awk '{print $1}' > "$vdir/$f.sha256"
    done
    echo "built $vdir/ytm-windows-x86_64.zip ($(sha256sum "$vdir/ytm-windows-x86_64.zip" | awk '{print $1}'))"
done
