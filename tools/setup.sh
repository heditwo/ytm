#!/usr/bin/env bash
# Installs what the build needs on Ubuntu 24.04, at pinned versions. Also works as root in an ubuntu:24.04 container.
#   setup.sh linux     build the Linux app
#   setup.sh test      build and test it
#   setup.sh windows   cross-compile the Windows app (downloads the Windows SDK from Microsoft)
set -euo pipefail

mode=${1:?usage: tools/setup.sh linux|test|windows}
blood=${BLOOD_VERSION:-$(cat "$(dirname "$0")/blood-version")}
[[ $blood =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || exit 2
wgpu=v29.0.1.1
wgpu_sha=95a4d90c071005a98d03eab348beaa6b07e16eb00d1dcdb9f8348f75eb97ec5a
xwin=0.10.0
llvm=20

sudo=; [[ $(id -u) == 0 ]] || sudo=sudo
packages=(ca-certificates curl git unzip zip xz-utils "clang-$llvm" "lld-$llvm" "llvm-$llvm")
case "$mode" in
    linux | test)
        packages+=(libmpv-dev libdbus-1-dev libwayland-dev libxkbcommon-dev libxcb1-dev libxcb-randr0-dev
            libharfbuzz-dev libfreetype-dev libfontconfig-dev)
        # The tests use a private D-Bus, a TLS server, a software GPU and Windows' tar.
        [[ $mode == linux ]] || packages+=(dbus systemd openssl python3 mesa-vulkan-drivers libarchive-tools) ;;
    windows) packages+=(libarchive-tools) ;;
    *) echo "unknown mode $mode" >&2; exit 2 ;;
esac
$sudo apt-get update -qq
$sudo env DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends "${packages[@]}" > /dev/null

# pkg/ui's tests call the compiler by this name on Linux.
[[ $mode != test ]] || $sudo ln -sf "/usr/lib/llvm-$llvm/bin/clang" /usr/local/bin/clang-23

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch() { curl -fsSL --retry 3 --proto '=https' -o "$2" "$1"; }

if [[ ! -d $HOME/.blood/toolchains/v$blood ]]; then
    # The installer checks the toolchain against the release's SHA256SUMS.
    fetch "https://github.com/anomalyco/blood/raw/v$blood/tools/install/install.sh" "$work/install.sh"
    sh "$work/install.sh" --version "$blood"
fi

if [[ $mode == windows ]]; then
    sdk=${XWIN_DIR:-$HOME/.cache/cargo-xwin/xwin}
    if [[ ! -d $sdk/sdk ]]; then
        name=xwin-$xwin-x86_64-unknown-linux-musl
        fetch "https://github.com/Jake-Shadle/xwin/releases/download/$xwin/$name.tar.gz" "$work/xwin.tar.gz"
        fetch "https://github.com/Jake-Shadle/xwin/releases/download/$xwin/$name.tar.gz.sha256" "$work/xwin.sha256"
        echo "$(cut -c1-64 "$work/xwin.sha256")  $work/xwin.tar.gz" | sha256sum -c --quiet
        tar -xzf "$work/xwin.tar.gz" -C "$work"
        "$work/$name/xwin" --accept-license --cache-dir "$work/cache" splat --output "$sdk"
    fi
elif [[ ! -f $HOME/.local/opt/wgpu-native/lib/libwgpu_native.a ]]; then
    fetch "https://github.com/gfx-rs/wgpu-native/releases/download/$wgpu/wgpu-linux-x86_64-release.zip" "$work/wgpu.zip"
    echo "$wgpu_sha  $work/wgpu.zip" | sha256sum -c --quiet
    mkdir -p "$HOME/.local/opt/wgpu-native"
    unzip -q -o "$work/wgpu.zip" -d "$HOME/.local/opt/wgpu-native"
fi

# Ubuntu's own clang is older, and these programs are not on PATH without a version suffix.
if [[ -n ${GITHUB_PATH:-} ]]; then
    printf '%s\n' "/usr/lib/llvm-$llvm/bin" "$HOME/.blood/toolchains/v$blood" >> "$GITHUB_PATH"
else
    echo "export PATH=/usr/lib/llvm-$llvm/bin:\$HOME/.blood/toolchains/v$blood:\$PATH"
fi
