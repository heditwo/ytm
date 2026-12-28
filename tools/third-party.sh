#!/usr/bin/env bash
# Prints the licenses of the code and fonts inside the ytm program.
set -euo pipefail
root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
section() { printf '== %s ==\n\n' "$1"; cat "$2"; printf '\n\n'; }
section "Blood packages and runtime" "$root/vendor/BLOOD-LICENSE.txt"
section "QuickJS" "$root/js/quickjs/LICENSE"
section "yt-dlp/ejs" "$root/js/ejs/LICENSE"
section "wgpu-native" "$root/vendor/WGPU-LICENSE.txt"
section "Lucide icons" "$root/assets/lucide/LICENSE"
section "Inter" "$root/vendor/ui/fonts/Inter-LICENSE.txt"
section "IBM Plex Mono" "$root/vendor/ui/fonts/IBMPlexMono-LICENSE.txt"
printf '== Libraries in the yt-dlp/ejs script ==\n\n'
sed -n '1,/\*\//p' "$root/js/ejs/yt.solver.lib.min.js"
