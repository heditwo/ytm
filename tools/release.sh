#!/usr/bin/env bash
set -euo pipefail

die() { echo "$*" >&2; exit 1; }
[[ $# == 2 && -s $2 ]] || die "usage: tools/release.sh <patch|minor|major|X.Y.Z> <notes-file>"
notes=$(cat "$2")
[[ $notes =~ [^[:space:]] ]] || die "Release notes are empty."
cd "$(dirname "$0")/.."
[[ $(git branch --show-current) == main ]] || die "Switch to main first."
[[ -z $(git status --porcelain) ]] || die "Commit or stash your changes first."
current=$(tools/version.sh)
IFS=. read -r major minor patch <<< "$current"
case $1 in
    patch) version=$major.$minor.$((patch+1)) ;;
    minor) version=$major.$((minor+1)).0 ;;
    major) version=$((major+1)).0.0 ;;
    *) version=$1 ;;
esac
[[ $version =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || die "Invalid version: $version"
tag=v$version
[[ $current != "$version" && $(printf '%s\n' "$current" "$version" | sort -V | tail -1) == "$version" ]] || die "$tag must be newer than v$current."
git fetch -q --no-tags origin main
git merge-base --is-ancestor FETCH_HEAD HEAD || die "Update main first."
existing=$(git ls-remote origin "refs/tags/$tag")
[[ -z $existing ]] || die "$tag already exists."
latest=$(gh release view --json tagName --jq .tagName)
[[ $latest == "v$current" ]] || die "Latest release is $latest. Check the release of v$current first."

tools/version.sh "$version" >/dev/null
git commit -m "Release $tag" -m "$notes" -- model/version.blood
sha=$(git rev-parse HEAD)
git push origin HEAD:main
for attempt in {1..30}; do
    run=$(gh run list --workflow release.yml --event push --commit "$sha" --limit 1 --json databaseId --jq '.[0].databaseId // empty')
    [[ -z $run ]] || break
    sleep 2
done
[[ -n $run ]] || die "No CI run found for $sha. Check GitHub Actions."
gh run watch "$run" --interval 15 --exit-status
tools/verify-release.sh "$tag" "$sha"
