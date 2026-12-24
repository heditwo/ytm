#!/usr/bin/env bash
# Runs the tests of every package, or of the packages in the arguments: tools/test.sh [blood test arguments]
# CI=1 is the default: it skips the tests that open browser windows or need real-time speed. To run them: CI= tools/test.sh
# The tests get a home folder of their own, so none can reach the user's ytm data.
set -euo pipefail

root=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
. "$root/tools/env.sh"
export CI=${CI-1}
export BLOOD_DB=${BLOOD_DB:-$root/.blood/db}
real_home=$HOME
export WGPU_NATIVE_DIR=${WGPU_NATIVE_DIR:-$HOME/.local/opt/wgpu-native}
home=$(mktemp -d "${TMPDIR:-/tmp}/ytm-test-home.XXXXXX")
trap 'rm -rf "$home"' EXIT
mkdir -p "$home/.cache" "$real_home/.cache/blood" /tmp/opencode
ln -s "$real_home/.blood" "$home/.blood"
ln -s "$real_home/.cache/blood" "$home/.cache/blood"
cd "$root"
[[ -d .blood/pkgs ]] || blood pkg fetch
env -u XDG_DATA_HOME -u XDG_CACHE_HOME -u XDG_CONFIG_HOME HOME="$home" blood test "$@"
