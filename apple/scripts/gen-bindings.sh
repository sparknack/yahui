#!/usr/bin/env bash
# Generates the Swift bindings of core/yahui-ffi with uniffi-bindgen-swift
# (library mode: the interface is read from the built library) into
# apple/Packages/YahuiKit:
#
#   Sources/YahuiFFI/yahui_ffi.swift   the Swift API (target YahuiFFI)
#   Headers/yahui_ffiFFI.h             the C declarations   } packed into
#   Headers/module.modulemap           module yahui_ffiFFI  } YahuiFFI.xcframework
#
# The output does not depend on the host: it runs on Linux and macOS.
#
#   apple/scripts/gen-bindings.sh           regenerate in place
#   apple/scripts/gen-bindings.sh --check   exit 1 if the committed files are stale
#
# core/yahui-ffi/tests/bindings.rs runs the same check in `cargo test`.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
pkg="$root/apple/Packages/YahuiKit"
check=0
[ "${1:-}" = "--check" ] && check=1

cd "$root/core"
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
cargo build -q -p yahui-ffi --features bindgen-cli --lib --bin uniffi-bindgen-swift
target="${CARGO_TARGET_DIR:-$root/core/target}/debug"
case "$(uname -s)" in
    Darwin) lib="$target/libyahui_ffi.dylib" ;;
    *) lib="$target/libyahui_ffi.so" ;;
esac

# Scratch: the fixed /tmp/yahui-gen-bindings, made fresh and removed by that literal path.
rm -rf /tmp/yahui-gen-bindings
mkdir /tmp/yahui-gen-bindings
trap 'rm -rf /tmp/yahui-gen-bindings' EXIT
out=/tmp/yahui-gen-bindings
"$target/uniffi-bindgen-swift" "$lib" "$out" \
    --swift-sources --headers --modulemap \
    --module-name yahui_ffiFFI --modulemap-filename module.modulemap

if [ "$check" = 1 ]; then
    status=0
    diff -u "$pkg/Sources/YahuiFFI/yahui_ffi.swift" "$out/yahui_ffi.swift" || status=1
    diff -u "$pkg/Headers/yahui_ffiFFI.h" "$out/yahui_ffiFFI.h" || status=1
    diff -u "$pkg/Headers/module.modulemap" "$out/module.modulemap" || status=1
    [ "$status" = 0 ] || echo "stale bindings: run apple/scripts/gen-bindings.sh" >&2
    exit "$status"
fi

mkdir -p "$pkg/Sources/YahuiFFI" "$pkg/Headers"
cp "$out/yahui_ffi.swift" "$pkg/Sources/YahuiFFI/yahui_ffi.swift"
cp "$out/yahui_ffiFFI.h" "$out/module.modulemap" "$pkg/Headers/"
echo "wrote $pkg/Sources/YahuiFFI/yahui_ffi.swift and $pkg/Headers/"
