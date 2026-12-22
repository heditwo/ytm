#!/usr/bin/env bash
# Builds ytm and runs `ytm install` (binary to ~/.local/bin, XDG desktop entry and icons).
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
(cd "$root" && cargo build --release -p ytm)
"$root/target/release/ytm" install
