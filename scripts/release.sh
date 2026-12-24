#!/usr/bin/env bash
# Sets the version, commits and pushes to main; CI builds and publishes v<version>, and every
# installed copy with "Install updates automatically" on updates to it.
# Usage: scripts/release.sh 0.2.0
set -euo pipefail
version=${1:?usage: scripts/release.sh <version>}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "version must look like 1.2.3" >&2; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
if [[ $(git branch --show-current) != main ]]; then
    echo "switch to main first: CI publishes only from there" >&2
    exit 1
fi
if [[ -n $(git status --porcelain) ]]; then
    echo "commit or stash your changes first" >&2
    exit 1
fi
if gh release view "v$version" > /dev/null 2>&1; then
    echo "v$version is released already" >&2
    exit 1
fi
current=$(tools/version.sh)
if [[ $current == "$version" || $(printf '%s\n' "$current" "$version" | sort -V | tail -1) != "$version" ]]; then
    echo "v$version is not newer than v$current, so nobody would update to it" >&2
    exit 1
fi
tools/version.sh "$version" > /dev/null
git commit -q -m "Release v$version" model/version.blood
git push -q origin HEAD
echo "Pushed v$version. Follow the build: gh run watch \$(gh run list --workflow release.yml --limit 1 --json databaseId --jq '.[0].databaseId')"