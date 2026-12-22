#!/usr/bin/env bash
# Helpers to drive the Windows 11 VM in ~/Work/vms/win11 for update tests.
#
#   vm.sh ssh <command...>          run a raw command over SSH (remote default shell is PowerShell)
#   vm.sh ps <script>               run a PowerShell script passed as one argument
#   vm.sh psfile <local-file>       run a local PowerShell script file
#   vm.sh put <local> <winpath>     copy a file to the VM (scp)
#   vm.sh get <winpath> <local>     copy a file from the VM (scp)
#   vm.sh env <url>                 set YTM_UPDATE_URL for user ytm (registry user env)
#   vm.sh unenv                     remove YTM_UPDATE_URL for user ytm
#   vm.sh task <script.cmd>         copy a .cmd file to C:\t\ytmtest.cmd and run it
#                                  in the interactive desktop session as ytm
#   vm.sh stop-ytm                  stop ytm processes and end task ytmtest
#   vm.sh shot <name>               screenshot to ~/Work/vms/win11/logs/<name>.png
#   vm.sh wait-file <winpath> <sec> wait until a Windows path exists
#   vm.sh wait-gone <winpath> <sec> wait until a Windows path is gone
#   vm.sh interactive-start         start the mouse/keyboard input helper in the session
#   vm.sh click <x> <y>             left click at screen coordinates
#   vm.sh move <x> <y>              move the mouse to screen coordinates
#   vm.sh type <text>               type text with SendKeys
set -euo pipefail

vm_dir=/home/hedi/Work/vms/win11
key=$vm_dir/id_ed25519
ssh_opts=(-p 22220 -i "$key" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=10 -o LogLevel=ERROR)
scp_opts=(-P 22220 -i "$key" -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -q)

cmd=${1:?command}
shift || true

ps_text() {
    local script="$1" enc
    enc=$(printf '%s' "$script" | iconv -f UTF-8 -t UTF-16LE | base64 -w0)
    ssh "${ssh_opts[@]}" ytm@127.0.0.1 "powershell -NoProfile -ExecutionPolicy Bypass -EncodedCommand $enc" 2>/dev/null
}

case "$cmd" in
    ssh)
        ssh "${ssh_opts[@]}" ytm@127.0.0.1 "$@"
        ;;
    ps)
        ps_text "$1"
        ;;
    psfile)
        ps_text "$(cat "$1")"
        ;;
    put)
        scp "${scp_opts[@]}" "$1" "ytm@127.0.0.1:$2"
        ;;
    get)
        scp "${scp_opts[@]}" "ytm@127.0.0.1:$1" "$2"
        ;;
    env)
        url="$1"
        ps_text "setx YTM_UPDATE_URL '$url' | Out-Null; [Environment]::SetEnvironmentVariable('YTM_UPDATE_URL','$url','User'); Write-Output ('userenv=' + [Environment]::GetEnvironmentVariable('YTM_UPDATE_URL','User'))"
        ;;
    unenv)
        ps_text "Remove-ItemProperty -Path HKCU:\\Environment -Name YTM_UPDATE_URL -ErrorAction SilentlyContinue; Write-Output ('userenv=' + [Environment]::GetEnvironmentVariable('YTM_UPDATE_URL','User'))"
        ;;
    task)
        ps_text "New-Item -ItemType Directory -Force -Path C:\\t,C:\\t\\input | Out-Null"
        scp "${scp_opts[@]}" "$1" "ytm@127.0.0.1:C:/t/ytmtest.cmd"
        ps_text "& schtasks.exe /Create /TN ytmtest /TR 'C:\\t\\ytmtest.cmd' /SC ONCE /ST 00:00 /IT /RU ytm /F *>&1 | Out-Null; & schtasks.exe /Run /TN ytmtest *>&1 | Out-Null; Write-Output task-started"
        ;;
    vbstask)
        ps_text "New-Item -ItemType Directory -Force -Path C:\\t | Out-Null"
        scp "${scp_opts[@]}" "$1" "ytm@127.0.0.1:C:/t/ytmtest.vbs"
        ps_text "& schtasks.exe /Create /TN ytmtest /TR 'wscript.exe C:\\t\\ytmtest.vbs' /SC ONCE /ST 00:00 /IT /RU ytm /F *>&1 | Out-Null; & schtasks.exe /Run /TN ytmtest *>&1 | Out-Null; Write-Output task-started"
        ;;
    stop-ytm)
        ps_text "& schtasks.exe /End /TN ytmtest *>&1 | Out-Null; Stop-Process -Name ytm,yt-dlp,qjs -Force -ErrorAction SilentlyContinue; Start-Sleep -Milliseconds 800; Write-Output stopped"
        ;;
    shot)
        "$vm_dir/screenshot.sh" "$1"
        ;;
    wait-file)
        path="$1"; timeout="${2:-120}"
        start=$(date +%s)
        while true; do
            if ps_text "if (Test-Path -LiteralPath '$path') { exit 0 } else { exit 1 }" >/dev/null 2>&1; then
                echo "found $path after $(( $(date +%s) - start ))s"
                exit 0
            fi
            if (( $(date +%s) - start > timeout )); then
                echo "timeout waiting for $path" >&2
                exit 1
            fi
            sleep 1
        done
        ;;
    wait-gone)
        path="$1"; timeout="${2:-120}"
        start=$(date +%s)
        while true; do
            if ! ps_text "if (Test-Path -LiteralPath '$path') { exit 0 } else { exit 1 }" >/dev/null 2>&1; then
                echo "gone $path after $(( $(date +%s) - start ))s"
                exit 0
            fi
            if (( $(date +%s) - start > timeout )); then
                echo "timeout waiting for $path to disappear" >&2
                exit 1
            fi
            sleep 1
        done
        ;;
    interactive-start)
        cat > /tmp/opencode/ytm-input.ps1 <<'PS1'
$ErrorActionPreference = 'SilentlyContinue'
Add-Type @"
using System;
using System.Runtime.InteropServices;
public class Inp {
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, uint dx, uint dy, uint d, UIntPtr e);
}
"@
Add-Type -AssemblyName System.Windows.Forms
$dir = 'C:\t\input'
New-Item -ItemType Directory -Force -Path $dir | Out-Null
Remove-Item -Path 'C:\t\input-ready.txt' -ErrorAction SilentlyContinue
Set-Content -Path 'C:\t\input-ready.txt' -Value 'ready'
while ($true) {
  Get-ChildItem -Path $dir -Filter '*.txt' | Sort-Object Name | ForEach-Object {
    $lines = Get-Content -LiteralPath $_.FullName
    foreach ($line in $lines) {
      if (-not $line) { continue }
      if ($line.StartsWith('click ')) {
        $p = $line.Split(' ')
        [Inp]::SetCursorPos([int]$p[1], [int]$p[2]) | Out-Null
        Start-Sleep -Milliseconds 150
        [Inp]::mouse_event(2,0,0,0,[UIntPtr]::Zero)
        Start-Sleep -Milliseconds 80
        [Inp]::mouse_event(4,0,0,0,[UIntPtr]::Zero)
      } elseif ($line.StartsWith('move ')) {
        $p = $line.Split(' ')
        [Inp]::SetCursorPos([int]$p[1], [int]$p[2]) | Out-Null
      } elseif ($line.StartsWith('type ')) {
        [System.Windows.Forms.SendKeys]::SendWait($line.Substring(5))
      } elseif ($line.StartsWith('keys ')) {
        [System.Windows.Forms.SendKeys]::SendWait($line.Substring(5))
      }
      Start-Sleep -Milliseconds 150
    }
    Remove-Item -LiteralPath $_.FullName -Force
  }
  Start-Sleep -Milliseconds 100
}
PS1
        ps_text "New-Item -ItemType Directory -Force -Path C:\\t,C:\\t\\input | Out-Null"
        scp "${scp_opts[@]}" /tmp/opencode/ytm-input.ps1 "ytm@127.0.0.1:C:/t/ytm-input.ps1"
        read -r -d '' input_script <<'PSEOF' || true
& schtasks.exe /End /TN ytminput *>&1 | Out-Null
Get-CimInstance Win32_Process -Filter "Name='powershell.exe'" | Where-Object { $_.CommandLine -like '*ytm-input.ps1*' } | ForEach-Object { Stop-Process -Id $_.ProcessId -Force -ErrorAction SilentlyContinue }
Start-Sleep -Milliseconds 300
& schtasks.exe /Create /TN ytminput /TR 'powershell.exe -NoProfile -ExecutionPolicy Bypass -WindowStyle Hidden -File C:\t\ytm-input.ps1' /SC ONCE /ST 00:00 /IT /RU ytm /F *>&1 | Out-Null
& schtasks.exe /Run /TN ytminput *>&1 | Out-Null
Write-Output input-started
PSEOF
        ps_text "$input_script"
        start=$(date +%s)
        while ! ps_text "if (Test-Path C:\\t\\input-ready.txt) { exit 0 } else { exit 1 }" >/dev/null 2>&1; do
            (( $(date +%s) - start > 30 )) && { echo "input helper did not start" >&2; exit 1; }
            sleep 1
        done
        echo input-ready
        ;;
    click|move)
        seq=$(date +%s%N)
        local_file="/tmp/opencode/input-$seq.txt"
        printf '%s %s %s\n' "$cmd" "$1" "$2" > "$local_file"
        mkdir -p /tmp/opencode
        ps_text "New-Item -ItemType Directory -Force -Path C:\\t\\input | Out-Null"
        scp "${scp_opts[@]}" "$local_file" "ytm@127.0.0.1:C:/t/input/$seq.txt"
        rm -f "$local_file"
        ;;
    type|keys)
        seq=$(date +%s%N)
        local_file="/tmp/opencode/input-$seq.txt"
        printf '%s %s\n' "$cmd" "$*" > "$local_file"
        mkdir -p /tmp/opencode
        ps_text "New-Item -ItemType Directory -Force -Path C:\\t\\input | Out-Null"
        scp "${scp_opts[@]}" "$local_file" "ytm@127.0.0.1:C:/t/input/$seq.txt"
        rm -f "$local_file"
        ;;
    *)
        echo "unknown vm.sh command: $cmd" >&2
        exit 2
        ;;
esac
