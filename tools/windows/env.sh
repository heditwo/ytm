# Sourced by the scripts that compile for Windows.
windows_target=x86_64-pc-windows-msvc
export XWIN_DIR=${XWIN_DIR:-$HOME/.cache/cargo-xwin/xwin}
export BLOOD_CC=$root/tools/cc/windows/clang

if [[ ! -f $XWIN_DIR/sdk/include/um/windows.h && ! -f $XWIN_DIR/sdk/include/um/Windows.h ]]; then
    echo "No Windows SDK in $XWIN_DIR. Run tools/setup.sh windows, or set XWIN_DIR." >&2
    exit 1
fi

compile_windows_c() {
    "$BLOOD_CC" --target=$windows_target -fms-runtime-lib=dll -std=c23 -Wall -Wextra -Wshadow -Werror \
        -DWIN32_LEAN_AND_MEAN -DNOMINMAX -DUNICODE -D_UNICODE -DCOBJMACROS -c "$@"
}
