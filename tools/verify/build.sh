#!/usr/bin/env bash
# Builds one commit in a scratch checkout and prints the folder with its programs: build.sh COMMIT SLOT
# The programs are kept by commit. A slot is a checkout with its own Blood store, so the next build is quick.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)
cache=${YTM_VERIFY_CACHE:-$HOME/.cache/ytm-verify}
sha=$(git -C "$root" rev-parse --verify "$1^{commit}")
src=$cache/src/$2
# The caller's blood can be a wrapper that limits the number of builds; env.sh of older commits puts the real one first.
blood=$(command -v blood || echo "$HOME/.blood/bin/blood")

toolchain=$("$blood" --version | sha256sum | cut -c1-8)
dump=$(cat "$here/parsers.blood.in" "$here/parsers.py" | sha256sum | cut -c1-8)
bin=$cache/bin/$sha-$toolchain
mkdir -p "$cache/src" "$bin"
exec 8> "$cache/src/$2.lock"
flock 8
echo "$bin"

checkout() {
    mkdir -p "$src"
    rm -f "$src/innertube/verify_dump.blood"
    GIT_INDEX_FILE=$cache/src/$2.index git -C "$root" --work-tree="$src" read-tree --reset -u "$sha"
}
checkout "$@"
[[ -x $bin/ytm && -x $bin/bench-frames && -x $bin/bench-parse && -x $bin/parsers-$dump ]] && exit 0

cd "$src"
. tools/env.sh
export BLOOD_DB=$src/.blood/db
log() { echo "$(date +%T) ${sha:0:7}: $*" >&2; }
build() {
    log "build $1"
    "$blood" build "$1" -o "$2.new" > "$bin/build.log" 2>&1 || { cat "$bin/build.log" >&2; exit 1; }
    mv "$2.new" "$2"
}

lock=$(sha256sum package.lock)
if [[ ! -d .blood/pkgs || $(cat .blood/verify-lock 2> /dev/null) != "$lock" ]]; then
    "$blood" pkg fetch >&2
    echo "$lock" > .blood/verify-lock
fi

if [[ ! -x $bin/ytm ]]; then
    mkdir -p out
    # The release script calls the real blood. Building first makes its own build a cache hit.
    log "build app"
    (cd app && "$blood" build -o ../out/ytm) > "$bin/build.log" 2>&1 || { cat "$bin/build.log" >&2; exit 1; }
    package=tools/package.sh
    # Commits before the scripts got one name for each task.
    [[ -x $package ]] || package=tools/build-linux.sh
    log "$package"
    "$package" > "$bin/build.log" 2>&1 || { cat "$bin/build.log" >&2; exit 1; }
    tar -tzf out/ytm-linux-x86_64.tar.gz | sort > "$bin/linux.list"
    cp out/ytm "$bin/ytm.new" && mv "$bin/ytm.new" "$bin/ytm"
fi
if [[ ! -x $bin/bench-frames || ! -x $bin/bench-parse ]]; then
    # A store keeps inlining decisions from earlier commits, which can change frame times by 30%.
    store=$BLOOD_DB
    export BLOOD_DB=$src/.blood/db-bench
    rm -rf "$BLOOD_DB"
    build bench/frames "$bin/bench-frames"
    build bench/parse "$bin/bench-parse"
    rm -rf "$BLOOD_DB"
    export BLOOD_DB=$store
fi
if [[ ! -x $bin/parsers-$dump ]]; then
    "$here/parsers.py" "$src"
    # One program per package: the dump takes the place of the package's own.
    for f in innertube/main.blood innertube/dump.blood; do rm -f "$f"; done
    grep -q '^ *entry:' innertube/package.blood ||
        sed -i 's/^\( *\)version: .*/&\n\1entry: "ytm.innertube.main"/' innertube/package.blood
    # A parser with new parameters breaks only the dump, so let the other checks run.
    (build ytm.innertube.main "$bin/parsers-$dump") || log "no parser dump: see parsers.blood.in"
    checkout "$@"
fi
