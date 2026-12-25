# Source before running blood here: . tools/env.sh
export MISE_QUIET=1
command -v blood > /dev/null || export PATH="$HOME/.blood/bin:$PATH"
BLOOD_WS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/.." && pwd)"
export BLOOD_CC="$BLOOD_WS_DIR/tools/cc/clang"
# Releases must start on every x86-64 PC. Blood's default needs AVX2.
export BLOOD_CPU="${BLOOD_CPU:--march=x86-64}"
