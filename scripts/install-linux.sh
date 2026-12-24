#!/usr/bin/env bash
# Builds ytm and runs `ytm install` (binary to ~/.local/bin, XDG desktop entry and icon).
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
"$root/tools/build-linux.sh" --exe
"$root/out/ytm" install