#!/usr/bin/env bash
# End-to-end update test in the Windows 11 VM (~/Work/vms/win11).
#
# Usage: scripts/test-update/run-test.sh [a] [b] [c] [d]
#   a  CLI update from the install folder, then start the GUI to clean *.old
#   b  GUI auto-update, "Update ready · Restart" pill, click Restart
#   c  checksum mismatch is refused and changes nothing
#   d  uninstall, stop processes, remove YTM_UPDATE_URL
#   With no arguments, runs a b c d in order.
#
# Env:
#   OUTDIR        packages from prepare-packages.sh (default ~/Work/worktrees/ytm/update-test-out)
#   OLD_VERSION   default 0.1.2, the last Rust version
#   NEW_VERSION   default 0.2.0
#   PORT          good release server port (default 18080)
#   BAD_PORT      bad checksum release server port (default 18081)
#   B_CLICK_X/B_CLICK_Y  Restart pill click coordinates (default 790 50)
set -uo pipefail

root=$(cd "$(dirname "$0")/../.." && pwd)
vm="$root/scripts/test-update/vm.sh"
vm_dir=/home/hedi/Work/vms/win11
outdir=${OUTDIR:-$HOME/Work/worktrees/ytm/update-test-out}
oldver=${OLD_VERSION:-0.1.2}
newver=${NEW_VERSION:-0.2.0}
port=${PORT:-18080}
badport=${BAD_PORT:-18081}
click_x=${B_CLICK_X:-790}
click_y=${B_CLICK_Y:-50}
stamp=$(date +%Y%m%d-%H%M%S)
logs="$outdir/test-logs-$stamp"
mkdir -p "$logs"
result="$logs/result.txt"
checks=("$@")
[[ ${#checks[@]} -eq 0 ]] && checks=(a b c d)

declare -A server_pids=()
failures=0
pass() { echo "PASS: $*" | tee -a "$result"; }
fail() { echo "FAIL: $*" | tee -a "$result"; failures=$((failures + 1)); }
note() { echo "NOTE: $*" | tee -a "$result"; }

cleanup_servers() {
    for p in "${!server_pids[@]}"; do
        kill "${server_pids[$p]}" 2>/dev/null || true
    done
    server_pids=()
}
trap cleanup_servers EXIT

shot() {
    local name="$1"
    "$vm_dir/screenshot.sh" "$name" >/dev/null
    cp "$vm_dir/logs/$name.png" "$logs/$name.png"
    echo "$logs/$name.png"
}

start_server() {
    local p="$1" dir="$2" ver="$3" sums="$4" log="$5"
    [[ -n ${server_pids[$p]:-} ]] && kill "${server_pids[$p]}" 2>/dev/null
    rm -f "$log"
    local args=(--dir "$dir" --version "$ver" --port "$p" --log "$log")
    [[ -n $sums ]] && args+=(--sums "$sums")
    setsid nohup python3 "$root/scripts/test-update/fake-release.py" "${args[@]}" >> "$logs/server-$p.console" 2>&1 < /dev/null &
    server_pids[$p]=$!
    for _ in $(seq 1 50); do
        curl -sf "http://127.0.0.1:$p/health" >/dev/null 2>&1 && break
        sleep 0.1
    done
    if curl -sf "http://127.0.0.1:$p/health" >/dev/null 2>&1; then
        pass "fake release server on :$p serving $ver from $dir"
    else
        fail "fake release server on :$p did not start"
        return 1
    fi
    if "$vm" ps "try { if ((Invoke-WebRequest -UseBasicParsing -TimeoutSec 8 'http://10.0.2.2:$p/health').StatusCode -eq 200) { exit 0 } else { exit 1 } } catch { exit 1 }" >/dev/null 2>&1; then
        pass "VM reaches host release server at http://10.0.2.2:$p"
    else
        fail "VM cannot reach host release server at http://10.0.2.2:$p"
    fi
}

# Names in a package; `runtime` are the ones that `ytm install` copies.
package_files() {
    local ver="$1" mode="${2:-full}" f
    for f in "$outdir/v$ver"/*.sha256; do
        f=${f##*/}; f=${f%.sha256}
        [[ $f == zip || ($mode == runtime && $f == *.txt) ]] || echo "$f"
    done
}

expected_hashes() {
    local f
    package_files "$@" | while read -r f; do
        echo "$f=$(cat "$outdir/v$1/$f.sha256")"
    done | sort
}

# Compares two lists of names without regard to order.
same_names() { [[ $(tr ' ' '\n' <<< "$1" | sed '/^$/d' | sort) == $(tr ' ' '\n' <<< "$2" | sed '/^$/d' | sort) ]]; }

installed_hashes() {
    "$vm" ps '
$dir = Join-Path $env:LOCALAPPDATA "Programs\ytm"
if (-not (Test-Path $dir)) { Write-Output "DIR_MISSING"; exit 0 }
Get-ChildItem -LiteralPath $dir -File | Sort-Object Name | ForEach-Object {
    Write-Output ($_.Name + "=" + (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLower())
}' | tr -d '\r'
}

installed_names() {
    "$vm" ps '
$dir = Join-Path $env:LOCALAPPDATA "Programs\ytm"
if (Test-Path $dir) { Get-ChildItem -LiteralPath $dir -File | Sort-Object Name | ForEach-Object { Write-Output $_.Name } }' | tr -d '\r'
}

hash_check() {
    local label="$1" wantver="$2" mode="${3:-runtime}" got
    got=$(installed_hashes | grep -v '\.old=' | sort)
    local want
    want=$(expected_hashes "$wantver" "$mode")
    if [[ "$got" == "$want" ]]; then
        pass "$label: installed files match version $wantver"
    else
        fail "$label: installed files differ from version $wantver"
        diff <(echo "$want") <(echo "$got") | tee -a "$result" || true
    fi
}

wait_ytm_running() {
    local tries=${1:-60}
    for _ in $(seq 1 "$tries"); do
        if "$vm" ps "if (Get-Process ytm -ErrorAction SilentlyContinue) { exit 0 } else { exit 1 }" >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.5
    done
    return 1
}

deploy_old() {
    echo "=== deploying old $oldver ===" | tee -a "$result"
    "$vm" stop-ytm >/dev/null
    "$vm" ps '
$dir = Join-Path $env:LOCALAPPDATA "Programs\ytm"
if (Test-Path $dir) { Remove-Item -LiteralPath $dir -Recurse -Force -ErrorAction SilentlyContinue }
New-Item -ItemType Directory -Force -Path C:\t | Out-Null
New-Item -ItemType Directory -Force -Path C:\t\ytm-old | Out-Null
' >/dev/null
    "$vm" put "$outdir/v$oldver/ytm-windows-x86_64.zip" "C:/t/ytm-old.zip"
    "$vm" ps '
Remove-Item -Path C:\t\ytm-old\* -Recurse -Force -ErrorAction SilentlyContinue
& tar.exe -xf C:\t\ytm-old.zip -C C:\t\ytm-old
if ($LASTEXITCODE -ne 0) { Write-Output "TAR_FAILED=$LASTEXITCODE"; exit 1 }
$out = & C:\t\ytm-old\ytm.exe install 2>&1 | Out-String
$code = $LASTEXITCODE
[IO.File]::WriteAllText("C:\t\deploy-old.out", $out + "EXIT=$code`n")
' > "$logs/deploy-old.ps.out" 2>&1
    "$vm" get "C:/t/deploy-old.out" "$logs/deploy-old.out" >/dev/null 2>&1 || true
    if grep -q "EXIT=0" "$logs/deploy-old.out" 2>/dev/null; then
        pass "installed old package with ytm.exe install"
    else
        fail "ytm.exe install failed"
        cat "$logs/deploy-old.out" | tee -a "$result" || true
    fi
    hash_check "deploy old $oldver" "$oldver" runtime
    local names
    names=$(installed_names | tr '\n' ' ')
    if same_names "$names" "$(package_files "$oldver" runtime)"; then
        pass "install folder has exactly the runtime files ytm install copies"
    else
        fail "unexpected install folder contents: $names"
    fi
}

run_cli_update() {
    local url="$1" tag="$2"
    cat > "$logs/$tag-update.ps1" <<EOF
\$env:YTM_UPDATE_URL = '$url'
\$inst = Join-Path \$env:LOCALAPPDATA 'Programs\\ytm'
Set-Location \$inst
\$out = (& .\\ytm.exe update 2>&1 | ForEach-Object { \$_.ToString() }) -join [Environment]::NewLine
\$code = \$LASTEXITCODE
[IO.File]::WriteAllText('C:\\t\\update-$tag.out', \$out + [Environment]::NewLine + 'EXIT=' + \$code + [Environment]::NewLine)
EOF
    "$vm" psfile "$logs/$tag-update.ps1" > "$logs/$tag-update.console.txt" 2>&1 || true
    "$vm" get "C:/t/update-$tag.out" "$logs/$tag-cli-update.out" >/dev/null 2>&1 || true
}

start_gui() {
    local url="$1" tag="$2"
    cat > "$logs/$tag-gui.vbs" <<EOF
Set sh = CreateObject("WScript.Shell")
sh.Environment("PROCESS")("YTM_UPDATE_URL") = "$url"
inst = sh.ExpandEnvironmentStrings("%LOCALAPPDATA%") & "\\Programs\\ytm"
sh.CurrentDirectory = inst
sh.Run """" & inst & "\\ytm.exe""", 1, False
EOF
    "$vm" vbstask "$logs/$tag-gui.vbs" >/dev/null
}

server_requests() {
    local log="$1" needle="$2"
    grep -c -- "$needle" "$log" 2>/dev/null || true
}

find_pill_centroid() {
    local img="$1"
    magick "$img" -crop 1280x320+0+0 +repage -fuzz 15% -fill white -opaque 'srgb(67,146,247)' -fill black +opaque white \
        -define connected-components:verbose=true -connected-components 8 null: 2>&1 | awk '
{
    bbox=$2; split(bbox,a,"x"); w=a[1]; split(a[2],b,"+"); h=b[1];
    area=$4+0;
    if (w>=100 && w<=260 && h>=15 && h<=40 && w/h>=2.5 && area>=1200) {
        split($3,c,",");
        if (area>best) { best=area; cx=c[1]; cy=c[2]; info=bbox }
    }
}
END { if (best) print cx, cy; else print "NONE" }'
}

check_a() {
    echo "===== CHECK A: CLI update, GUI cleans .old =====" | tee -a "$result"
    local url="http://10.0.2.2:$port/repos/heditwo/ytm/releases/latest"
    local slog="$logs/server-good-a.requests.log"
    start_server "$port" "$rel_good" "$newver" "" "$slog" || return
    "$vm" env "$url" >/dev/null
    deploy_old
    run_cli_update "$url" a
    cat "$logs/a-cli-update.out" 2>/dev/null | tee -a "$result" || true
    if grep -q "^EXIT=0" "$logs/a-cli-update.out" 2>/dev/null; then
        pass "a: ytm.exe update exited 0"
    else
        fail "a: ytm.exe update exited non-zero"
    fi
    if grep -q "$newver" "$logs/a-cli-update.out" 2>/dev/null; then
        pass "a: update output names $newver"
    else
        fail "a: update output does not name $newver"
    fi
    hash_check "a after CLI update" "$newver" full
    local olds
    olds=$(installed_names | grep '\.old$' | tr '\n' ' ')
    if same_names "$olds" "$(package_files "$oldver" runtime | sed 's/$/.old/')"; then
        pass "a: all installed runtime files kept as *.old"
    else
        fail "a: *.old files are [$olds]"
    fi
    [[ $(server_requests "$slog" '/releases/latest') -ge 1 ]] && pass "a: release JSON requested" || fail "a: release JSON not requested"
    [[ $(server_requests "$slog" 'SHA256SUMS') -ge 1 ]] && pass "a: SHA256SUMS requested" || fail "a: SHA256SUMS not requested"
    [[ $(server_requests "$slog" 'ytm-windows-x86_64.zip') -ge 1 ]] && pass "a: zip requested" || fail "a: zip not requested"

    start_gui "$url" a
    if wait_ytm_running 60; then
        pass "a: GUI started in interactive session"
    else
        fail "a: GUI did not start"
    fi
    if "$vm" wait-gone 'C:\Users\ytm\AppData\Local\Programs\ytm\ytm.exe.old' 30 >/dev/null 2>&1; then
        pass "a: GUI start removed ytm.exe.old"
    else
        fail "a: ytm.exe.old still present after GUI start"
    fi
    local left
    left=$(installed_names | grep -c '\.old$' || true)
    [[ $left == 0 ]] && pass "a: no *.old files remain" || fail "a: $left *.old files remain"
    local final_names
    final_names=$(installed_names | tr '\n' ' ')
    if same_names "$final_names" "$(package_files "$newver")"; then
        pass "a: install folder has the files from the new zip after cleanup"
    else
        fail "a: unexpected install folder contents after cleanup: $final_names"
    fi
    local procpath
    procpath=$("$vm" ps '(Get-Process ytm -ErrorAction SilentlyContinue | Select-Object -First 1).Path' | tr -d '\r')
    [[ $procpath == *'\Programs\ytm\ytm.exe' ]] && pass "a: running process is installed ytm.exe" || fail "a: running process path is $procpath"
    sleep 2
    shot "update-a-old-cleaned" | tee -a "$result"
    "$vm" stop-ytm >/dev/null
    cleanup_servers
}

check_b() {
    echo "===== CHECK B: GUI auto-update and Restart pill =====" | tee -a "$result"
    local url="http://10.0.2.2:$port/repos/heditwo/ytm/releases/latest"
    local slog="$logs/server-good-b.requests.log"
    start_server "$port" "$rel_good" "$newver" "" "$slog" || return
    "$vm" env "$url" >/dev/null
    deploy_old
    "$vm" ps '
$p = Join-Path $env:LOCALAPPDATA "ytm\settings.json"
if (Test-Path $p) {
    try {
        $j = Get-Content -LiteralPath $p -Raw | ConvertFrom-Json
        if ($null -ne $j.PSObject.Properties["auto_update"] -and $j.auto_update -eq $false) {
            $j.auto_update = $true
            ($j | ConvertTo-Json -Depth 20) | Set-Content -LiteralPath $p
            Write-Output "auto_update set to true"
        } else { Write-Output "settings ok" }
    } catch { Write-Output ("settings parse error: " + $_.Exception.Message) }
} else { Write-Output "no settings.json yet" }
' | tee -a "$result"
    start_gui "$url" b
    if wait_ytm_running 60; then
        pass "b: GUI old version started"
    else
        fail "b: GUI did not start"
    fi
    local oldpid
    oldpid=$("$vm" ps '(Get-Process ytm -ErrorAction SilentlyContinue | Select-Object -First 1).Id' | tr -d '\r\n')
    note "old GUI pid=$oldpid"
    local done=0 new_ytm_hash state
    new_ytm_hash=$(cat "$outdir/v$newver/ytm.exe.sha256")
    for _ in $(seq 1 120); do
        state=$("$vm" ps '
$dir = Join-Path $env:LOCALAPPDATA "Programs\ytm"
$old = Test-Path (Join-Path $dir "ytm.exe.old")
$h = ""
$exe = Join-Path $dir "ytm.exe"
if (Test-Path $exe) { $h = (Get-FileHash -LiteralPath $exe -Algorithm SHA256).Hash.ToLower() }
Write-Output ("old=" + $old + " hash=" + $h)
' | tr -d '\r')
        if [[ $state == "old=True hash=$new_ytm_hash" ]]; then
            done=1
            break
        fi
        sleep 1
    done
    if [[ $done == 1 ]]; then
        pass "b: GUI downloaded, verified and installed $newver in place"
    else
        fail "b: GUI did not install $newver within 120s (last state: $state)"
        installed_names | tee -a "$result"
    fi
    [[ $(server_requests "$slog" 'ytm-windows-x86_64.zip') -ge 1 ]] && pass "b: zip downloaded" || fail "b: zip not downloaded"
    [[ $(server_requests "$slog" 'SHA256SUMS') -ge 1 ]] && pass "b: SHA256SUMS downloaded" || fail "b: SHA256SUMS not downloaded"
    sleep 3
    local pill_shot pill_pos
    pill_shot=$(shot "update-b-pill")
    echo "$pill_shot" | tee -a "$result"
    if [[ -n ${B_CLICK_X:-} && -n ${B_CLICK_Y:-} ]]; then
        note "using configured click position (${B_CLICK_X:-},${B_CLICK_Y:-})"
    else
        pill_pos=$(find_pill_centroid "$pill_shot")
        if [[ $pill_pos != NONE* ]]; then
            click_x=${pill_pos% *}
            click_y=${pill_pos#* }
            pass "b: update pill located on screen at ($click_x,$click_y)"
        else
            fail "b: update pill not found in screenshot; clicking default ($click_x,$click_y)"
        fi
    fi
    # Click the Restart button in the update pill.
    "$vm" interactive-start >/dev/null
    local before_latest
    before_latest=$(server_requests "$slog" '/releases/latest')
    note "clicking Restart at ($click_x,$click_y), pid=$oldpid"
    "$vm" click "$click_x" "$click_y"
    local newpid="" 
    for _ in $(seq 1 40); do
        newpid=$("$vm" ps '(Get-Process ytm -ErrorAction SilentlyContinue | Select-Object -First 1).Id' | tr -d '\r\n')
        if [[ -n $newpid && $newpid != "$oldpid" ]]; then
            break
        fi
        sleep 0.5
    done
    if [[ -n $newpid && $newpid != "$oldpid" ]]; then
        pass "b: Restart click started a new ytm process (pid $oldpid -> $newpid)"
    else
        fail "b: no new ytm process after Restart click"
    fi
    local old_alive
    old_alive=$("$vm" ps "if (Get-Process -Id $oldpid -ErrorAction SilentlyContinue) { 'yes' } else { 'no' }" | tr -d '\r\n')
    [[ $old_alive == no ]] && pass "b: old GUI process exited after Restart click" || fail "b: old GUI process $oldpid still running"
    local newver_seen=0
    for _ in $(seq 1 30); do
        if grep -q "ua='ytm/$newver'" "$slog" 2>/dev/null; then
            newver_seen=1
            break
        fi
        sleep 1
    done
    [[ $newver_seen == 1 ]] && pass "b: restarted GUI identified itself as ytm/$newver to the update server" || fail "b: no update check from ytm/$newver within 30s of restart"
    if "$vm" wait-gone 'C:\Users\ytm\AppData\Local\Programs\ytm\ytm.exe.old' 30 >/dev/null 2>&1; then
        pass "b: restarted process removed ytm.exe.old"
    else
        fail "b: ytm.exe.old still present after restart"
    fi
    local left
    left=$(installed_names | grep -c '\.old$' || true)
    [[ $left == 0 ]] && pass "b: no *.old files remain after restart" || fail "b: $left *.old files remain after restart"
    hash_check "b after restart" "$newver" full
    local count
    count=$("$vm" ps '@(Get-Process ytm -ErrorAction SilentlyContinue).Count' | tr -d '\r')
    [[ $count == 1 ]] && pass "b: exactly one ytm process after restart" || fail "b: $count ytm processes after restart"
    sleep 3
    local after_latest
    after_latest=$(server_requests "$slog" '/releases/latest')
    note "latest requests before click=$before_latest after=$after_latest (new process checks again if after>before)"
    shot "update-b-restarted" | tee -a "$result"
    "$vm" stop-ytm >/dev/null
    cleanup_servers
}

check_c() {
    echo "===== CHECK C: checksum mismatch is refused =====" | tee -a "$result"
    local url="http://10.0.2.2:$badport/repos/heditwo/ytm/releases/latest"
    local slog="$logs/server-bad-c.requests.log"
    start_server "$badport" "$rel_bad" "$newver" "$good_sums" "$slog" || return
    deploy_old
    run_cli_update "$url" c
    cat "$logs/c-cli-update.out" 2>/dev/null | tee -a "$result" || true
    if grep -q "^EXIT=0" "$logs/c-cli-update.out" 2>/dev/null; then
        fail "c: ytm.exe update exited 0 despite checksum mismatch"
    else
        pass "c: ytm.exe update exited non-zero"
    fi
    if grep -qi "checksum mismatch" "$logs/c-cli-update.out" 2>/dev/null; then
        pass "c: error reports checksum mismatch"
    else
        fail "c: error does not mention checksum mismatch"
    fi
    hash_check "c after refused update" "$oldver" runtime
    local names
    names=$(installed_names | tr '\n' ' ')
    if same_names "$names" "$(package_files "$oldver" runtime)"; then
        pass "c: no files added (no *.old or temp files)"
    else
        fail "c: unexpected install folder contents after refusal: $names"
    fi
    local parts
    parts=$("$vm" ps '$d = [IO.Path]::Combine($env:LOCALAPPDATA, "ytm", "cache", "updates"); if (Test-Path $d) { @(Get-ChildItem -LiteralPath $d -Filter ".ytm-update-*.part" -ErrorAction SilentlyContinue).Count } else { 0 }' | tr -d '\r')
    [[ $parts == 0 ]] && pass "c: temporary update archive removed after refusal" || fail "c: $parts temporary update archive(s) left behind"
    [[ $(server_requests "$slog" 'SHA256SUMS') -ge 1 ]] && pass "c: SHA256SUMS requested" || fail "c: SHA256SUMS not requested"
    [[ $(server_requests "$slog" 'ytm-windows-x86_64.zip') -ge 1 ]] && pass "c: bad zip requested" || fail "c: bad zip not requested"
    cleanup_servers
}

check_d() {
    echo "===== CHECK D: uninstall and cleanup =====" | tee -a "$result"
    cleanup_servers
    "$vm" stop-ytm >/dev/null
    "$vm" ps '
$dir = Join-Path $env:LOCALAPPDATA "Programs\ytm"
$exe = Join-Path $dir "ytm.exe"
if (Test-Path $exe) {
    $out = & $exe uninstall 2>&1 | Out-String
    $code = $LASTEXITCODE
    [IO.File]::WriteAllText("C:\t\uninstall-d.out", $out + "EXIT=$code`n")
    # The delayed removal of the folder ends with this SSH session.
    Start-Sleep 6
} else {
    [IO.File]::WriteAllText("C:\t\uninstall-d.out", "NOT_INSTALLED`n")
}
' > /dev/null 2>&1
    "$vm" get "C:/t/uninstall-d.out" "$logs/d-uninstall.out" >/dev/null 2>&1 || true
    cat "$logs/d-uninstall.out" 2>/dev/null | tee -a "$result" || true
    if "$vm" wait-gone 'C:\Users\ytm\AppData\Local\Programs\ytm' 20 >/dev/null 2>&1; then
        pass "d: install folder removed by uninstall"
    else
        fail "d: install folder still present after uninstall"
    fi
    cat > "$logs/d-cleanup.ps1" <<'PSEOF'
& schtasks.exe /End /TN ytmtest *>&1 | Out-Null
& schtasks.exe /End /TN ytminput *>&1 | Out-Null
& schtasks.exe /Delete /TN ytmtest /F *>&1 | Out-Null
& schtasks.exe /Delete /TN ytminput /F *>&1 | Out-Null
Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" | Where-Object { $_.CommandLine -like "*ytm-input.ps1*" } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Stop-Process -Name ytm,yt-dlp,qjs -Force -ErrorAction SilentlyContinue
Remove-Item -Path C:\t\ytm-old,C:\t\input,C:\t\ytm-old.zip,C:\t\ytm-input.ps1 -Recurse -Force -ErrorAction SilentlyContinue
PSEOF
    "$vm" psfile "$logs/d-cleanup.ps1" > /dev/null 2>&1 || true
    local procs
    procs=$("$vm" ps '@(Get-Process ytm,yt-dlp,qjs -ErrorAction SilentlyContinue).Count' | tr -d '\r')
    [[ $procs == 0 ]] && pass "d: no ytm/yt-dlp/qjs processes remain" || fail "d: $procs ytm-related processes remain"
    local out
    out=$("$vm" unenv | tr -d '\r')
    if [[ $out != *'userenv=http'* ]]; then
        pass "d: YTM_UPDATE_URL removed from user environment"
    else
        fail "d: YTM_UPDATE_URL still set: $out"
    fi
    local reg
    reg=$("$vm" ps '(Get-ItemProperty -Path HKCU:\Environment -Name YTM_UPDATE_URL -ErrorAction SilentlyContinue).YTM_UPDATE_URL' | tr -d '\r\n')
    [[ -z $reg ]] && pass "d: HKCU\Environment has no YTM_UPDATE_URL" || fail "d: HKCU\Environment still has YTM_UPDATE_URL=$reg"
    pass "d: VM left running"
}

# Prepare release directories from the built packages.
[[ -f "$outdir/v$oldver/ytm-windows-x86_64.zip" ]] || { echo "missing old package $outdir/v$oldver/ytm-windows-x86_64.zip; run prepare-packages.sh $oldver $newver" >&2; exit 2; }
[[ -f "$outdir/v$newver/ytm-windows-x86_64.zip" ]] || { echo "missing new package $outdir/v$newver/ytm-windows-x86_64.zip; run prepare-packages.sh $oldver $newver" >&2; exit 2; }

work="$logs/release"
rel_good="$work/good"
rel_bad="$work/bad"
good_sums="$work/good.SHA256SUMS"
mkdir -p "$rel_good" "$rel_bad"
cp "$outdir/v$newver/ytm-windows-x86_64.zip" "$rel_good/ytm-windows-x86_64.zip"
(
    cd "$rel_good"
    sha256sum ytm-windows-x86_64.zip > SHA256SUMS
)
cp "$rel_good/SHA256SUMS" "$good_sums"
cp "$good_sums" "$rel_bad/SHA256SUMS"
python3 - "$rel_good/ytm-windows-x86_64.zip" "$rel_bad/ytm-windows-x86_64.zip" <<'PY'
import sys
src, dst = sys.argv[1], sys.argv[2]
with open(src, "rb") as f:
    data = bytearray(f.read())
# Corrupt a block in the middle of the archive; the SHA256SUMS still has the original hash.
if len(data) > 200000:
    off = len(data) // 2
    for i in range(off, min(off + 64, len(data))):
        data[i] ^= 0xFF
with open(dst, "wb") as f:
    f.write(data)
PY
note "good release dir: $rel_good ($(cat "$outdir/v$newver/zip.sha256"))"
note "bad release dir: $rel_bad"

"$vm" ssh 'Write-Output ("vm=" + $env:COMPUTERNAME + " user=" + $env:USERNAME)' | tee -a "$result"

for c in "${checks[@]}"; do
    case "$c" in
        a) check_a ;;
        b) check_b ;;
        c) check_c ;;
        d) check_d ;;
        all) check_a; check_b; check_c; check_d ;;
        *) echo "unknown check $c" >&2; exit 2 ;;
    esac
done

cleanup_servers
echo "===== SUMMARY =====" | tee -a "$result"
if [[ $failures == 0 ]]; then
    echo "ALL CHECKS PASSED" | tee -a "$result"
else
    echo "$failures FAILURE(S)" | tee -a "$result"
fi
echo "logs and screenshots: $logs"
exit $((failures > 0 ? 1 : 0))
