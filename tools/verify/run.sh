#!/usr/bin/env bash
# Shows whether HEAD does the same as an older commit: tools/verify/run.sh [options] [BASE [HEAD]]
#   --only LIST   some of: archive,snapshots,parsers,bench,live,smoke,windows-c (separated by commas)
#   --windows     also build the full Windows zip
# Exit code: 0 all checks pass, 1 a check fails, 2 a check gives no answer (for example, no network).
# README.md in this folder tells what each check does.
set -euo pipefail

here=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
root=$(cd "$here/../.." && pwd)
export CI=1 MISE_QUIET=1
export YTM_VERIFY_CACHE=${YTM_VERIFY_CACHE:-$HOME/.cache/ytm-verify}

known=" archive snapshots parsers bench live smoke windows-c windows-zip "
checks=archive,snapshots,parsers,bench,live,smoke,windows-c
refs=()
while [[ $# -gt 0 ]]; do
    case "$1" in
        --only) checks=${2:?--only needs a list}; shift ;;
        --windows) checks+=,windows-zip ;;
        -h | --help) sed -n '2,6s/^# //p' "$0"; exit 0 ;;
        -*) echo "unknown option $1" >&2; exit 2 ;;
        *) refs+=("$1") ;;
    esac
    shift
done
IFS=, read -ra checks <<< "$checks"
for check in "${checks[@]}"; do
    [[ $known == *" $check "* ]] || { echo "unknown check $check" >&2; exit 2; }
done
[[ ${#refs[@]} -le 2 ]] || { echo "usage: $0 [options] [BASE [HEAD]]" >&2; exit 2; }
command -v magick > /dev/null || { echo "ImageMagick is not installed" >&2; exit 2; }

base=$(git -C "$root" rev-parse --verify "${refs[0]:-84222b2}^{commit}")
head=$(git -C "$root" rev-parse --verify "${refs[1]:-HEAD}^{commit}")
[[ ${#refs[@]} == 2 || -z $(git -C "$root" status --porcelain -uno) ]] ||
    echo "Changes that are not committed are not in this comparison." >&2

slot=head-$(basename "$root")
base_bin=$("$here/build.sh" "$base" base)
head_bin=$("$here/build.sh" "$head" "$slot")
src=$YTM_VERIFY_CACHE/src/$slot
dump=$(cat "$here/parsers.blood.in" "$here/parsers.py" | sha256sum | cut -c1-8)

report=$root/out/verify/${base:0:7}-${head:0:7}
rm -rf "$report" && mkdir -p "$report"
git -C "$root" archive "$base" innertube/fixtures | tar -x -C "$report" --strip-components=1

check_archive() {
    diff "$base_bin/linux.list" "$head_bin/linux.list" | sed 's/^/  /' || return 1
    echo "  the same $(wc -l < "$head_bin/linux.list") names in ytm-linux-x86_64.tar.gz"
}

check_windows_c() {
    local log=$report/windows-c.log missing
    local script=("$src/tools/check.sh" windows)
    [[ -x ${script[0]} ]] || script=("$src/tools/build-windows.sh" --check-c)
    "${script[@]}" > "$log" 2>&1 || { tail -20 "$log" | sed 's/^/  /'; return 1; }
    # The script skips a source that moved out of its folders, and says nothing.
    missing=$(comm -23 \
        <(git -C "$root" ls-tree -r --name-only "$head" |
            grep -E '^(.*/windows/[^/]*|vendor/ui/win/[^/]*|js/js_shim|player/mpv_shim)\.c$' |
            grep -vE '^vendor/(repro|upstream-qa)/' | sed 's|^vendor/ui/||' | LC_ALL=C sort) \
        <(sed -n 's/^ok //p' "$log" | LC_ALL=C sort))
    [[ -z $missing ]] || { sed 's/^/  not compiled: /' <<< "$missing"; return 1; }
    echo "  $(grep -c '^ok ' "$log") files compile"
}

check_windows_zip() {
    local log=$report/windows-zip.log
    local script=("$src/tools/package.sh" windows)
    [[ -x ${script[0]} ]] || script=("$src/tools/build-windows.sh")
    YTM_WIN_DEPS=$YTM_VERIFY_CACHE/windows-deps "${script[@]}" > "$log" 2>&1 ||
        { tail -20 "$log" | sed 's/^/  /'; return 1; }
    diff <(printf '%s\n' README.txt THIRD-PARTY.txt libmpv-2.dll qjs.exe yt-dlp.exe ytm.exe) \
        <(bsdtar -tf "$src/out/ytm-windows-x86_64.zip" | LC_ALL=C sort) | sed 's/^/  /' || return 1
    echo "  ytm-windows-x86_64.zip has the usual files"
}

run_checks() {
    local result=0 check code verdict summary=()
    for check in "${checks[@]}"; do
        echo "== $check"
        code=0
        case "$check" in
            archive) check_archive || code=$? ;;
            windows-c) check_windows_c || code=$? ;;
            windows-zip) check_windows_zip || code=$? ;;
            *) "$here/compare.py" "$check" "$base_bin" "$head_bin" "$report" "$dump" || code=$? ;;
        esac
        case "$code" in
            0) verdict=PASS ;;
            2) verdict="NO ANSWER (the base fails too)"; [[ $result == 1 ]] || result=2 ;;
            *) verdict=FAIL; result=1 ;;
        esac
        summary+=("$(printf '%-12s %s' "$check" "$verdict")")
    done
    echo "== ${base:0:7} -> ${head:0:7}"
    printf '%s\n' "${summary[@]}"
    return "$result"
}

run_checks 2>&1 | tee "$report/report.txt"
