#!/usr/bin/env bash
# Works on vendor/, our copy of Blood's pkg/ui. See vendor/UPSTREAM.md.
#   vendor.sh check                         vendor/ is upstream's pkg/ui with vendor/patches and nothing else
#   vendor.sh tree DIR                      put upstream's files with the patches in DIR, one Git commit per patch
#   vendor.sh test [--unpatched] [FILE...]  run upstream's own tests on the patched files
#   vendor.sh repro [LETTER...]             run the programs of vendor/issues on upstream's files
# Upstream's files come from GitHub once and stay in .blood/upstream.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
tag=v0.0.19
commit=2d107f137191b2c89b36998034017627a48fbf34
work=$root/.blood/upstream
source=$work/blood
parts=(app authority doc handoff render_plan tokens)

usage() { sed -n '3,6s/^# *//p' "${BASH_SOURCE[0]}" >&2; exit 2; }

fetch_source() {
    [[ $(git -C "$source" rev-parse HEAD 2> /dev/null) == "$commit" ]] && return
    rm -rf "$source"
    mkdir -p "$work"
    git -c advice.detachedHead=false clone -q --depth 1 --filter=blob:none --sparse --branch "$tag" \
        https://github.com/anomalyco/blood.git "$source"
    [[ $(git -C "$source" rev-parse HEAD) == "$commit" ]] || { echo "$tag is not $commit" >&2; exit 1; }
    git -C "$source" sparse-checkout set --no-cone /pkg/ui/ /pkg/abi/ /pkg/verify/ /tools/ui-preview/
}

in_git() { git -C "$1" -c user.name=ytm -c user.email=ytm@localhost -c commit.gpgsign=false "${@:2}"; }

# pkg/ui/app is vendor/ui.app, and so on.
make_tree() {
    local dir=$1 part patch
    fetch_source
    mkdir -p "$dir/vendor"
    cp -r "$source/pkg/ui" "$dir/vendor/ui"
    for part in "${parts[@]}"; do mv "$dir/vendor/ui/$part" "$dir/vendor/ui.$part"; done
    git init -q "$dir"
    if [[ ${2:-} != history ]]; then
        for patch in "$root"/vendor/patches/*.patch; do
            git -C "$dir" apply "$patch"
        done
        return
    fi
    in_git "$dir" add -A
    in_git "$dir" commit -qm "pkg/ui $tag"
    for patch in "$root"/vendor/patches/*.patch; do
        in_git "$dir" apply --index "$patch"
        in_git "$dir" commit -qm "$(basename "$patch" .patch)"
    done
}

check() {
    local tree
    tree=$(mktemp -d)
    trap "rm -rf '$tree'" EXIT
    make_tree "$tree"
    # Not copied: other platforms, examples and most upstream tests. Not in a patch: binary fonts and wgpu's headers.
    local changes
    changes=$(cd "$tree" && diff -rq vendor "$root/vendor" | grep -vE \
        -e '^Only in vendor/ui: (android|desktop|examples|inbox|terminal|web)$' \
        -e '^Only in vendor/.*: [a-z0-9_]+_tests\.blood$' \
        -e "^Only in $root/vendor: (issues|patches|repro|[A-Z-]+\.(md|txt))\$" \
        -e "^Only in $root/vendor/ui: fonts\$" \
        -e "^Only in $root/vendor/ui/linux/third_party: webgpu\$") || true
    [[ -z $changes ]] || { printf 'vendor/ is not upstream with vendor/patches:\n%s\n' "$changes" >&2; exit 1; }
    echo "vendor/ is pkg/ui $tag with $(ls "$root"/vendor/patches/*.patch | wc -l) patches"
}

# Upstream looks for them only in /usr/local.
add_wgpu_headers() { cp -r "$root/vendor/ui/linux/third_party/webgpu" "$1/linux/third_party/"; }

# Upstream's folders, tests and manifests, because its tests read their own sources by path.
run_tests() {
    local dir=$work/test part
    rm -rf "$dir"
    if [[ ${1:-} == --unpatched ]]; then
        shift
        fetch_source
        mkdir -p "$dir"
    else
        make_tree "$dir"
        mkdir "$dir/pkg"
        mv "$dir/vendor/ui" "$dir/pkg/ui"
        for part in "${parts[@]}"; do mv "$dir/vendor/ui.$part" "$dir/pkg/ui/$part"; done
        find "$dir/pkg" -name '*_tests.blood' -delete
        find "$source/pkg/ui" \( -name '*_tests.blood' -o -name package.blood \) -printf '%P\n' |
            while read -r file; do cp "$source/pkg/ui/$file" "$dir/pkg/ui/$file"; done
        mkdir -p "$dir/assets/lucide"
        cp "$root/assets/lucide/masks.bin" "$dir/assets/lucide/"
        cp -r "$root/vendor/ui/fonts" "$dir/pkg/ui/"
    fi
    cp -rn "$source/pkg" "$source/tools" "$dir/"
    add_wgpu_headers "$dir/pkg/ui"
    printf 'Workspace { members: ["pkg/abi", "pkg/verify", "pkg/ui", %s] }\n' \
        "$(printf '"pkg/ui/%s", ' "${parts[@]}" | sed 's/, $//')" > "$dir/workspace.blood"
    . "$root/tools/env.sh"
    [[ $# -gt 0 ]] || set -- --all-reaching ui "${parts[@]/#/ui.}"
    (cd "$dir" && blood test "$@")
}

# Each letter has the command of its issue and the text that shows the problem.
repro() {
    local dir=$work/repro letter folder command expect
    fetch_source
    . "$root/tools/env.sh"
    [[ $# -gt 0 ]] || set -- a b b2 c d e f g h i j k l m n o
    rm -rf "$dir"
    cp -r "$root/vendor/repro" "$dir"
    cp -r "$source/pkg/ui" "$source/pkg/abi" "$source/pkg/verify" "$dir/ui/pkg/"
    add_wgpu_headers "$dir/ui/pkg/ui"
    for letter in "$@"; do
        folder=$letter
        case $letter in
            a) command="blood pkg lock && env -u BLOOD_CC blood build app.main -o out" expect="inline assembly is disabled" ;;
            b) command="env -u BLOOD_CC blood build pkg -o out" expect="is not allowed in 'c_flags'" ;;
            b2) command="env -u BLOOD_CC blood build pkg -o out" expect="'webgpu/webgpu.h' file not found" ;;
            c) command="env -u CI -u BLOOD_CPU BLOOD_CC=\$PWD/pkg/ccwrap blood test pkg" expect="__blood_heap_allocs: TLS definition" ;;
            d) command="blood test good" expect="bad/bad.blood" ;;
            o) command="blood test app" expect="unsupported closure" ;;
            h) command="blood build repro_h.main -o out && ./out --headless-render out.png && magick out.png -format '%[pixel:p{200,20}]' info:" expect="(0,200,0" ;;
            k) command="blood test pkg/repro_k" expect="no method" ;;
            m) command="blood test pkg/repro_m" expect="extra_struct_field: line_height" ;;
            i) command="blood test pkg/repro/repro_i_tests.blood" expect="rejected dot_call: text_fit" ;;
            e) command="blood test pkg/repro/repro_e_tests.blood" expect="repro_e_tests.blood:34" ;;
            f) command="blood test pkg/repro/repro_f_tests.blood" expect="repro_f_tests.blood:33" ;;
            g) command="blood test pkg/repro/repro_g_tests.blood" expect="repro_g_tests.blood:52" ;;
            j) command="blood test pkg/repro/repro_j_tests.blood" expect="repro_j_tests.blood:9)" ;;
            l) command="blood test pkg/repro/repro_l_tests.blood" expect="repro_l_tests.blood:34" ;;
            n) command="blood test pkg/repro/repro_n_tests.blood" expect="repro_n_tests.blood:40" ;;
            *) usage ;;
        esac
        [[ $letter != [e-n] ]] || folder=ui
        (cd "$dir/$folder" && sh -c "$command") > "$dir/$letter.log" 2>&1 || true
        if grep -qF "$expect" "$dir/$letter.log"; then
            echo "$letter: reproduced"
        else
            echo "$letter: not reproduced, see $dir/$letter.log"
        fi
    done
}
case ${1:-} in
    check) check ;;
    tree) make_tree "${2:?usage: vendor.sh tree DIR}" history ;;
    test) run_tests "${@:2}" ;;
    repro) repro "${@:2}" ;;
    *) usage ;;
esac
