#!/usr/bin/env bash
# Builds ytm and runs `ytm install`, which copies the binary to ~/.local/bin and installs the
# desktop entry and icons into the user's XDG data folders.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd)
(cd "$root" && cargo build --release -p ytm)
"$root/target/release/ytm" install
