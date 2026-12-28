#!/usr/bin/env bash
# Prints the app's version, or sets it: tools/version.sh [1.2.3]
set -euo pipefail
file=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)/model/version.blood
if [[ $# -gt 0 ]]; then
    [[ $1 =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "version must look like 1.2.3" >&2; exit 1; }
    sed -i "s/^pub const VERSION: str = \".*\"\$/pub const VERSION: str = \"$1\"/" "$file"
fi
version=$(sed -n 's/^pub const VERSION: str = "\([0-9]*\.[0-9]*\.[0-9]*\)"$/\1/p' "$file")
[[ -n $version ]] || { echo "no version in $file" >&2; exit 1; }
echo "$version"
