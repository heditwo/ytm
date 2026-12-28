#!/usr/bin/env bash
set -euo pipefail
cd "${1:-.}"
linux=ytm-linux-x86_64.tar.gz
windows=ytm-windows-x86_64.zip
sha256sum "$linux" "$windows" | cmp - SHA256SUMS
tar -tzf "$linux" | grep -Fx 'ytm-linux-x86_64/ytm'
unzip -tq "$windows"
files=$(unzip -Z1 "$windows")
for file in ytm.exe libmpv-2.dll yt-dlp.exe qjs.exe; do
    grep -Fx "$file" <<< "$files"
done
