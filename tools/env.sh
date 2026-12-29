# Source before running blood here: . tools/env.sh
export MISE_QUIET=1
BLOOD_WS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/.." && pwd)"
blood_version=${BLOOD_VERSION:-$(cat "$BLOOD_WS_DIR/tools/blood-version")}
if [[ -x $HOME/.blood/toolchains/v$blood_version/blood ]]; then
    export PATH="$HOME/.blood/toolchains/v$blood_version:$PATH"
elif ! command -v blood >/dev/null; then
    export PATH="$HOME/.blood/bin:$PATH"
fi
export BLOOD_CC="$BLOOD_WS_DIR/tools/cc/clang"
# Releases must start on every x86-64 PC. Blood's default needs AVX2.
export BLOOD_CPU="${BLOOD_CPU:--march=x86-64}"
