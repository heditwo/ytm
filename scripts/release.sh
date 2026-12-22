#!/usr/bin/env bash
# Sets the version, commits and pushes; CI builds and publishes v<version>.
# Usage: scripts/release.sh 0.2.0
set -euo pipefail
version=${1:?usage: scripts/release.sh <version>}
[[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || { echo "version must look like 1.2.3" >&2; exit 1; }
root=$(cd "$(dirname "$0")/.." && pwd)
cd "$root"
if [[ -n $(git status --porcelain) ]]; then
    echo "commit or stash your changes first" >&2
    exit 1
fi
if gh release view "v$version" > /dev/null 2>&1; then
    echo "v$version is released already" >&2
    exit 1
fi
sed -i "/^\[workspace.package\]/,/^\[/s/^version *= *\"[^\"]*\"/version = \"$version\"/" Cargo.toml
cargo update --workspace --quiet
git add Cargo.toml Cargo.lock
git commit -q -m "Release v$version"
git push -q origin HEAD
echo "Pushed v$version. Follow the build: gh run watch \$(gh run list --workflow release.yml --limit 1 --json databaseId --jq '.[0].databaseId')"
