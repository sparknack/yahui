#!/usr/bin/env bash
# Builds core/yahui-ffi as a static library for Apple targets and assembles
# apple/Packages/YahuiKit/YahuiFFI.xcframework (the package's binary target
# YahuiFFIRust), with the committed C header and modulemap
# (apple/Packages/YahuiKit/Headers, from gen-bindings.sh).
#
#   apple/scripts/build-rust-apple.sh            macOS (aarch64-apple-darwin)
#   apple/scripts/build-rust-apple.sh --ios      + iOS device and simulator
#   apple/scripts/build-rust-apple.sh --debug    debug profile instead of release
#
# The iOS slices carry the device's Tailscale node (cargo feature `tailnet`;
# docs/02-gateway/02.09-device-tailnet.md): --ios first runs build-tailnet.sh,
# whose Go archive rustc bundles into libyahui_ffi.a. The macOS slice is built
# without it.
#
# Needs macOS with Xcode (xcodebuild, the SDKs and clang: `ring` compiles C
# and assembly per target), the Rust targets (`rustup target add …`) and,
# with --ios, Go.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
pkg="$root/apple/Packages/YahuiKit"
ios=0
profile=release
for a in "$@"; do
    case "$a" in
        --ios) ios=1 ;;
        --debug) profile=debug ;;
        *) echo "usage: $0 [--ios] [--debug]" >&2; exit 2 ;;
    esac
done

targets=(aarch64-apple-darwin)
[ "$ios" = 1 ] && targets+=(aarch64-apple-ios aarch64-apple-ios-sim)

# MACOSX_DEPLOYMENT_TARGET is left to the caller: rustc applies it to the host
# proc-macros too, and on macOS 27 / Xcode 27 proc-macros linked with 15.0 were
# not loadable ("can't find crate for tokio_macros"). The static library's
# own minimum does not matter: the app's final link sets it.
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-18.0}"

[ "$ios" = 1 ] && "$root/apple/scripts/build-tailnet.sh"

cd "$root/core"
flags=()
[ "$profile" = release ] && flags+=(--release)
args=()
for t in "${targets[@]}"; do
    case "$t" in
        *-apple-ios*)
            # (bash 3.2 on macOS: an empty array must not be expanded under set -u)
            YAHUI_TAILNET_LIB_DIR="$root/apple/build/tailnet/$t" \
                cargo build -p yahui-ffi --lib --target "$t" --features tailnet ${flags[@]+"${flags[@]}"} ;;
        *)
            cargo build -p yahui-ffi --lib --target "$t" ${flags[@]+"${flags[@]}"} ;;
    esac
    args+=(-library "${CARGO_TARGET_DIR:-$root/core/target}/$t/$profile/libyahui_ffi.a" -headers "$pkg/Headers")
done

# The old xcframework is removed by its literal path relative to the checked repository root.
cd "$root"
[ -f apple/Packages/YahuiKit/Package.swift ] || { echo "not the repository root: $root" >&2; exit 1; }
rm -rf apple/Packages/YahuiKit/YahuiFFI.xcframework
xcodebuild -create-xcframework "${args[@]}" -output "$pkg/YahuiFFI.xcframework"
echo "wrote $pkg/YahuiFFI.xcframework (${targets[*]}, $profile)"
