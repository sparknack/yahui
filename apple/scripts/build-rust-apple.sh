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
# Needs macOS with Xcode (xcodebuild, the SDKs and clang: `ring` compiles C
# and assembly per target) and the Rust targets (`rustup target add …`).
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

cd "$root/core"
flags=()
[ "$profile" = release ] && flags+=(--release)
args=()
for t in "${targets[@]}"; do
    # (bash 3.2 on macOS: an empty array must not be expanded under set -u)
    cargo build -p yahui-ffi --lib --target "$t" ${flags[@]+"${flags[@]}"}
    args+=(-library "${CARGO_TARGET_DIR:-$root/core/target}/$t/$profile/libyahui_ffi.a" -headers "$pkg/Headers")
done

# The old xcframework is removed by its literal path relative to the checked repository root.
cd "$root"
[ -f apple/Packages/YahuiKit/Package.swift ] || { echo "not the repository root: $root" >&2; exit 1; }
rm -rf apple/Packages/YahuiKit/YahuiFFI.xcframework
xcodebuild -create-xcframework "${args[@]}" -output "$pkg/YahuiFFI.xcframework"
echo "wrote $pkg/YahuiFFI.xcframework (${targets[*]}, $profile)"
