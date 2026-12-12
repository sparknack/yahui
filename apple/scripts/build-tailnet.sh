#!/usr/bin/env bash
# Builds the device's Tailscale node (core/yahui-tailnet/go, a Go package over
# tsnet; docs/02-gateway/02.09-device-tailnet.md) as the static library
# libyahui_tailnet.a, one per Rust target triple, into
# apple/build/tailnet/<triple>/ (git-ignored). The Rust crate core/yahui-tailnet
# links it with its feature `embedded`, from the directory named by
# YAHUI_TAILNET_LIB_DIR; build-rust-apple.sh --ios runs this script first.
#
#   apple/scripts/build-tailnet.sh             iOS device, iOS Simulator (arm64), macOS (arm64, for tests)
#   apple/scripts/build-tailnet.sh --testnet   also apple/build/tailnet/yahui-testnet for this Mac (tests only)
#
# Needs macOS with Xcode (the SDKs and clang, through xcrun) and Go. The
# archives are built with exactly the toolchain that go.mod's toolchain line
# names (GOTOOLCHAIN set to it), whichever Go is installed; the go command
# fetches it when it is not the installed one. Build tags:
# core/yahui-tailnet/go/build-tags.txt. The archives carry no DWARF and no
# local paths (-trimpath).
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
src="$root/core/yahui-tailnet/go"
out="$root/apple/build/tailnet"
testnet=0
for a in "$@"; do
    case "$a" in
        --testnet) testnet=1 ;;
        *) echo "usage: $0 [--testnet]" >&2; exit 2 ;;
    esac
done

command -v go >/dev/null || { echo "go is not installed (https://go.dev/dl/)" >&2; exit 1; }
toolchain="$(awk '$1 == "toolchain" { print $2 }' "$src/go.mod")"
[ -n "$toolchain" ] || { echo "$src/go.mod has no toolchain line" >&2; exit 1; }
export GOTOOLCHAIN="$toolchain"
have="$(cd "$src" && go env GOVERSION)" ||
    { echo "cannot run Go $toolchain (GOTOOLCHAIN=$toolchain; is it downloadable from here?)" >&2; exit 1; }
[ "$have" = "$toolchain" ] || { echo "the go command runs $have, not $toolchain" >&2; exit 1; }
tags="$(grep -v '^#' "$src/build-tags.txt" | grep . | paste -sd, -)"
# Same default as build-rust-apple.sh; the app's final link sets its own.
ios_min="${IPHONEOS_DEPLOYMENT_TARGET:-18.0}"
# Go's own minimum for macOS.
mac_min="${MACOSX_DEPLOYMENT_TARGET:-13.0}"

# build TRIPLE GOOS SDK CLANG_TARGET
build() {
    local triple=$1 goos=$2 sdk=$3 target=$4 cc sysroot lib
    cc="$(xcrun --sdk "$sdk" --find clang)"
    sysroot="$(xcrun --sdk "$sdk" --show-sdk-path)"
    lib="$out/$triple/libyahui_tailnet.a"
    mkdir -p "$out/$triple"
    # The C parts (runtime/cgo, the exports) are compiled for the target and
    # SDK; Go's linker copies their platform (device or simulator) into go.o.
    (cd "$src" && GOOS="$goos" GOARCH=arm64 CGO_ENABLED=1 CC="$cc" \
        CGO_CFLAGS="-O2 -target $target -isysroot '$sysroot'" \
        CGO_LDFLAGS="-target $target -isysroot '$sysroot'" \
        go build -buildmode=c-archive -trimpath -buildvcs=false -tags "$tags" \
            -ldflags=-w -o "$lib" .)
    echo "$triple: $lib ($(stat -f %z "$lib" | awk '{printf "%.1f MiB", $1 / 1048576}'))"
}

build aarch64-apple-ios ios iphoneos "arm64-apple-ios$ios_min"
build aarch64-apple-ios-sim ios iphonesimulator "arm64-apple-ios$ios_min-simulator"
build aarch64-apple-darwin darwin macosx "arm64-apple-macos$mac_min"

if [ "$testnet" = 1 ]; then
    (cd "$src" && CGO_ENABLED=0 go build -trimpath -buildvcs=false -tags "$tags" \
        -o "$out/yahui-testnet" ./cmd/yahui-testnet)
    echo "testnet: $out/yahui-testnet"
fi
