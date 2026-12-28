#!/usr/bin/env bash
set -euo pipefail
tag=${1:?usage: tools/verify-release.sh vX.Y.Z COMMIT}
sha=$(git rev-parse --verify "${2:?missing release commit}^{commit}")
repo=$(gh repo view --json nameWithOwner --jq .nameWithOwner)
ref=$(git ls-remote origin "refs/tags/$tag")
[[ ${ref%%[[:space:]]*} == "$sha" ]] || { echo "Unexpected commit for $tag" >&2; exit 1; }
dir=$(mktemp -d)
trap 'rm -rf "$dir"' EXIT
gh release download "$tag" --dir "$dir"
tools/check-archives.sh "$dir"
for attempt in {1..12}; do
    latest=$(curl --fail --silent --show-error --retry 2 "https://api.github.com/repos/$repo/releases/latest" |
        jq -r 'select(.draft == false and .prerelease == false) |
            select([.assets[] | select(.size > 0 and .browser_download_url) | .name] |
            contains(["SHA256SUMS","ytm-linux-x86_64.tar.gz","ytm-windows-x86_64.zip"])) | .tag_name')
    if [[ $latest == "$tag" ]]; then
        echo "Verified https://github.com/$repo/releases/tag/$tag and the public update feed."
        exit 0
    fi
    sleep 5
done
echo "Public update feed does not list $tag with all assets." >&2
exit 1
