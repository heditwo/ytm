# Source before running blood here: . tools/env.sh
export MISE_QUIET=1
export PATH="$HOME/.blood/bin:$PATH"
BLOOD_WS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]:-$0}")/.." && pwd)"
export BLOOD_CC="$BLOOD_WS_DIR/tools/cc/clang"
