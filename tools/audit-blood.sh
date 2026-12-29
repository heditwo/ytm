#!/usr/bin/env bash
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
. tools/env.sh
version=$(blood --version | awk 'NR==1 {print $2}')
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 2
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
report=$root/out/blood-audit
mkdir -p "$report"
summary=$report/report.md
echo "# Blood $version compatibility" > "$summary"

git clone -q --depth 1 --filter=blob:none --sparse --branch "v$version" \
    https://github.com/anomalyco/blood.git "$work/blood"
git -C "$work/blood" sparse-checkout set pkg/ui pkg/abi pkg/verify pkg/gpu pkg/motion pkg/color
cp -r vendor/repro/ui "$work/probes"
cp -r "$work/blood/pkg/." "$work/probes/pkg"
cp -r vendor/ui/linux/third_party/webgpu "$work/probes/pkg/ui/linux/third_party/"
sed -i 's/members: \[/members: ["pkg\/gpu", "pkg\/motion", "pkg\/color", /' "$work/probes/workspace.blood"

probe() {
    local name=$1 label=$2 log=$report/$1.log status
    shift 2
    if timeout 300 "$@" > "$log" 2>&1; then
        status=passed
    elif grep -q 'assert failed' "$log"; then
        status='assertion failed'
    elif grep -q 'rejected dot_call:' "$log"; then
        status='API unavailable'
    else
        status='check log'
    fi
    printf -- '- %s: %s (%s.log)\n' "$label" "$status" "$name" | tee -a "$summary"
}

echo '## Unpatched UI' >> "$summary"
(
    cd "$work/probes"
    for id in e f g i j l n; do
        test_file="pkg/repro/repro_${id}_tests.blood"
        label=$(sed -n 's/^test "\(.*\)" {.*/\1/p' "$test_file")
        probe "$id" "$label" blood test "$test_file"
    done
    probe k "Legacy Runner.upload_image" blood test pkg/repro_k
    sed -i 's/let img = r.upload_image(ui.app.MAIN, rgba.view_of(), 1u64, 1u64)/let img = ui.ImageId.none()\n        let _ = r.with_window(ui.app.MAIN, |mut sh| { img = sh.replace_image(img, rgba.view_of(), 1u64, 1u64) })/' pkg/repro_k/repro_k_tests.blood
    probe upload "Artwork via Runner.with_window" blood test pkg/repro_k
    probe m "Line height" blood test pkg/repro_m
)
echo '## Native source checks (no runtime test)' >> "$summary"
(
    cd "$work/blood/pkg/ui"
    probe wayland 'Wayland secondary button' grep -F UI_BUTTON_RIGHT linux/wayland_linux.c
    probe x11 'X11 secondary button' grep -F UI_BUTTON_RIGHT linux/x11_linux.c
    probe headless 'Opt-in headless input' grep -F BLOOD_UI_HEADLESS_SCRIPT linux/shell_linux.c
    probe shapes 'Linux shape cache' grep -F SHAPE_CACHE_CAP linux/text_linux.c
    probe icon 'Windows icon' grep -F WM_SETICON win/shell_win.c
    probe leave 'Windows mouse leave' grep -F WM_MOUSELEAVE win/shell_win.c
    probe middle 'Windows middle button' grep -F WM_MBUTTONDOWN win/shell_win.c
    probe right 'Windows right button' grep -F WM_RBUTTONDOWN win/shell_win.c
)
echo '## Patch status against unmodified upstream' >> "$summary"
git init -q "$work/tree"
cp -r "$work/blood/pkg/ui" "$work/tree/ui"
for part in app authority doc handoff render_plan tokens; do
    mv "$work/tree/ui/$part" "$work/tree/ui.$part"
done
for patch in "$root"/vendor/patches/*.patch; do
    name=$(basename "$patch" .patch)
    if (cd "$work/tree" && git apply -p2 --verbose --check -R "$patch") 2>"$report/$name.log"; then
        status="already applied"
    elif (cd "$work/tree" && git apply -p2 --verbose --check "$patch") 2>"$report/$name.log"; then
        status="applies"
    else
        status="review"
    fi
    printf -- '- %s: %s\n' "$name" "$status" >> "$summary"
done

echo '## Application' >> "$summary"
mkdir "$work/app"
cp -r app auth assets bench discord innertube js media model offline platform player system theme vendor views *.blood "$work/app/"
cd "$work/app"
blood pkg lock > "$report/lock.log" 2>&1
probe app "ytm with refreshed packages" blood check
grep -q 'ytm with refreshed packages: passed' "$summary"
