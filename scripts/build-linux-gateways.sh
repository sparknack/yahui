#!/usr/bin/env bash
# Builds the static Linux gateways the Mac app carries and uploads to Linux
# machines (x86_64 and aarch64, musl, static), reproducibly:
#
#   scripts/build-linux-gateways.sh OUT_DIR
#
# Pinned tools, fetched once into the cache (YAHUI_BUILD_CACHE, default
# build/linux-gateways-cache): Rust 1.97.0 with the two musl targets (rustup),
# Zig 0.14.1 (checked by SHA-256) as C compiler and linker through
# cargo-zigbuild 0.20.1 (`cargo install --locked`). `cargo build --release
# --locked`, stripped. Runs on Linux (x86_64 or aarch64) and on a Mac with
# Apple silicon; release builds are made on Linux and passed to
# apple/scripts/package-mac-release.sh (--linux-gateways OUT_DIR), see
# docs/06-release/06.01-mac-release.md.
#
# Writes OUT_DIR/yahui-gateway-linux-x86_64, OUT_DIR/yahui-gateway-linux-aarch64,
# OUT_DIR/SHA256SUMS and OUT_DIR/BUILD_NUMBER. YAHUI_VERSION (default:
# apple/VERSION) and YAHUI_COMMIT (default: git rev-parse --short=12 HEAD) go
# into `yahui-gateway --version`; YAHUI_BUILD_NUMBER (default: now, UTC
# YYYYMMDD.HHMM) into `yahui-gateway build-info`, and into BUILD_NUMBER, which
# apple/scripts/package-mac-release.sh gives the app and the macOS gateway.
set -euo pipefail

[ $# -eq 1 ] || { echo "usage: $0 OUT_DIR" >&2; exit 2; }
root="$(cd "$(dirname "$0")/.." && pwd)"
out="$(mkdir -p "$1" && cd "$1" && pwd)"
cache="${YAHUI_BUILD_CACHE:-$root/build/linux-gateways-cache}"
mkdir -p "$cache"

RUST=1.97.0
ZIG=0.14.1
ZIGBUILD=0.20.1
case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)   zig_pkg="zig-x86_64-linux-$ZIG";  zig_sha=24aeeec8af16c381934a6cd7d95c807a8cb2cf7df9fa40d359aa884195c4716c ;;
  Linux-aarch64)  zig_pkg="zig-aarch64-linux-$ZIG"; zig_sha=f7a654acc967864f7a050ddacfaa778c7504a0eca8d2b678839c21eea47c992b ;;
  Darwin-arm64)   zig_pkg="zig-aarch64-macos-$ZIG"; zig_sha=39f3dc5e79c22088ce878edc821dedb4ca5a1cd9f5ef915e9b3cc3053e8faefa ;;
  *) echo "unsupported build host $(uname -s) $(uname -m)" >&2; exit 2 ;;
esac

sha256() { if command -v sha256sum >/dev/null; then sha256sum "$1" | cut -d' ' -f1; else shasum -a 256 "$1" | cut -d' ' -f1; fi; }

if [ ! -x "$cache/$zig_pkg/zig" ]; then
  echo "fetching $zig_pkg"
  curl -sSfL --retry 3 -o "$cache/zig.tar.xz" "https://ziglang.org/download/$ZIG/$zig_pkg.tar.xz"
  got="$(sha256 "$cache/zig.tar.xz")"
  # Nothing is deleted: a bad download is overwritten by the next run's curl, a checked one stays.
  [ "$got" = "$zig_sha" ] || { echo "zig: SHA-256 $got, expected $zig_sha ($cache/zig.tar.xz)" >&2; exit 1; }
  tar -xJf "$cache/zig.tar.xz" -C "$cache"
fi
export PATH="$cache/$zig_pkg:$cache/zigbuild/bin:$PATH"
export RUSTUP_TOOLCHAIN="$RUST"
rustup toolchain list | grep -q "^$RUST" || rustup toolchain install --profile minimal "$RUST"
rustup target add --toolchain "$RUST" x86_64-unknown-linux-musl aarch64-unknown-linux-musl >/dev/null
if ! cargo-zigbuild --version 2>/dev/null | grep -q " $ZIGBUILD"; then
  cargo install --locked --root "$cache/zigbuild" cargo-zigbuild --version "$ZIGBUILD"
fi

export YAHUI_VERSION="${YAHUI_VERSION:-$(cat "$root/apple/VERSION")}"
export YAHUI_COMMIT="${YAHUI_COMMIT:-$(git -C "$root" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)}"
export YAHUI_BUILD_NUMBER="${YAHUI_BUILD_NUMBER:-$(date -u +%Y%m%d.%H%M)}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$cache/target}"
export CARGO_PROFILE_RELEASE_STRIP=true CARGO_INCREMENTAL=0
sums=""
for arch in x86_64 aarch64; do
  t="$arch-unknown-linux-musl"
  echo "building yahui-gateway $YAHUI_VERSION ($YAHUI_COMMIT) build $YAHUI_BUILD_NUMBER for $t"
  (cd "$root/core" && cargo zigbuild --release --locked -p yahui-gateway --bin yahui-gateway --target "$t")
  cp "$CARGO_TARGET_DIR/$t/release/yahui-gateway" "$out/yahui-gateway-linux-$arch.part"
  mv -f "$out/yahui-gateway-linux-$arch.part" "$out/yahui-gateway-linux-$arch"
  chmod 755 "$out/yahui-gateway-linux-$arch"
  sums="$sums$(cd "$out" && sha256 "yahui-gateway-linux-$arch")  yahui-gateway-linux-$arch
"
done
printf '%s' "$sums" > "$out/SHA256SUMS"
printf '%s\n' "$YAHUI_BUILD_NUMBER" > "$out/BUILD_NUMBER"
# Static: no program interpreter (musl, static-pie or static).
if command -v file >/dev/null; then
  for arch in x86_64 aarch64; do
    f="$(file -b "$out/yahui-gateway-linux-$arch")"
    case "$f" in *"dynamically linked"*) echo "yahui-gateway-linux-$arch is not static: $f" >&2; exit 1 ;; esac
    echo "yahui-gateway-linux-$arch: $f"
  done
fi
cat "$out/SHA256SUMS"
