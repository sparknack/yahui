#!/bin/bash
# Build GhosttyKit.xcframework from the pinned upstream Ghostty plus Yahui's
# patches (apple/ghostty/patches; how the app uses them: apple/ghostty/EMBEDDING.md).
#
#   apple/scripts/build-ghosttykit.sh               # macOS: build apple/build/GhosttyKit.xcframework
#   apple/scripts/build-ghosttykit.sh --apply-only  # any OS: clone and patch only
#   apple/scripts/build-ghosttykit.sh --test [FILTER]  # any OS: zig build test (default filter "manual")
#
# Environment:
#   GHOSTTY_SRC_URL   clone from here instead of the pinned URL (e.g. a local clone)
#   YAHUI_ZIG_ROOT    where zig toolchains are kept (default ~/.local/share/yahui/zig)
#   GHOSTTYKIT_DIR    where the patched checkout and the xcframework go
#                     (default apple/build; can be outside the source tree). The
#                     script deletes nothing there: a build refuses to start while
#                     GhosttyKit.xcframework exists in it (the caller removes it)
#   GHOSTTYKIT_TARGET native-ios (macOS arm64 + iOS device + iOS simulator
#                     slices, patch 0004) or native (macOS only); unset: native-ios
#                     when the iOS SDK and its Metal toolchain are installed, else
#                     native with a note
#
# Needs git, curl, tar and, for the xcframework, Xcode (upstream HACKING.md asks
# for 26 or later; verified with 27.2 and the macOS 27 SDK) with the Metal
# toolchain (`xcrun metal`). No sudo, no Homebrew: zig is
# downloaded into the home directory and its SHA-256 checked against the pin.
# Written for macOS's /bin/bash 3.2.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
. "$ROOT/third_party/ghostty.pin"
PATCH_DIR="$ROOT/apple/ghostty/patches"
BUILD_DIR="${GHOSTTYKIT_DIR:-$ROOT/apple/build}"
SRC_DIR="$BUILD_DIR/ghosttykit-src"
OUT="$BUILD_DIR/GhosttyKit.xcframework"
ZIG_ROOT="${YAHUI_ZIG_ROOT:-$HOME/.local/share/yahui/zig}"

mode=build
filter=manual
while [ $# -gt 0 ]; do
  case "$1" in
    --apply-only) mode=apply ;;
    --test) mode=test
      if [ $# -gt 1 ] && [ "${2#--}" = "$2" ]; then filter="$2"; shift; fi ;;
    -h|--help) sed -n '2,24p' "$0"; exit 0 ;;
    *) echo "unknown argument: $1" >&2; exit 2 ;;
  esac
  shift
done

log() { echo "==> $*" >&2; }

if [ "$mode" = build ] && [ -n "${GHOSTTYKIT_DIR:-}" ] && [ -e "$OUT" ]; then
  echo "$OUT exists: remove it first (nothing under GHOSTTYKIT_DIR is deleted by this script)" >&2; exit 1
fi

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then sha256sum "$1" | cut -d' ' -f1
  else shasum -a 256 "$1" | cut -d' ' -f1; fi
}

# Fingerprint of the pin and the patch series, to reuse a patched checkout.
stamp() {
  {
    echo "$GHOSTTY_COMMIT"
    for p in "$PATCH_DIR"/*.patch; do cat "$p"; done
  } | { if command -v sha256sum >/dev/null 2>&1; then sha256sum; else shasum -a 256; fi; } | cut -d' ' -f1
}

checkout() {
  local want; want="$(stamp)"
  if [ -f "$SRC_DIR/.yahui-stamp" ] && [ "$(cat "$SRC_DIR/.yahui-stamp")" = "$want" ]; then
    log "patched source up to date: $SRC_DIR"
    return
  fi
  local url="${GHOSTTY_SRC_URL:-$GHOSTTY_URL}"
  log "fetching $url at $GHOSTTY_COMMIT"
  mkdir -p "$SRC_DIR"
  if [ ! -d "$SRC_DIR/.git" ]; then git -C "$SRC_DIR" init -q; fi
  git -C "$SRC_DIR" fetch -q --depth 1 "$url" "$GHOSTTY_COMMIT"
  git -C "$SRC_DIR" am --abort >/dev/null 2>&1 || true
  git -C "$SRC_DIR" checkout -q --detach -f FETCH_HEAD
  git -C "$SRC_DIR" clean -qfdx -e .zig-cache -e zig-out -e zig-pkg
  log "applying $(ls "$PATCH_DIR"/*.patch | wc -l | tr -d ' ') patches"
  GIT_COMMITTER_NAME=yahui GIT_COMMITTER_EMAIL=yahui@localhost \
    git -C "$SRC_DIR" am -q --keep-cr "$PATCH_DIR"/*.patch
  echo "$want" > "$SRC_DIR/.yahui-stamp"
}

zig_bin() {
  local os arch key url sum dir tarball
  case "$(uname -s)" in Darwin) os=MACOS ;; Linux) os=LINUX ;; *) echo "unsupported OS" >&2; exit 1 ;; esac
  case "$(uname -m)" in arm64|aarch64) arch=AARCH64 ;; x86_64) arch=X86_64 ;; *) echo "unsupported CPU" >&2; exit 1 ;; esac
  key="${arch}_${os}"
  eval "url=\${ZIG_URL_$key}"
  eval "sum=\${ZIG_SHA256_$key}"
  dir="$ZIG_ROOT/$ZIG_VERSION"
  tarball="$(basename "$url")"
  if [ ! -x "$dir/${tarball%.tar.xz}/zig" ]; then
    mkdir -p "$dir"
    log "downloading $url"
    curl -sSfL --retry 3 -o "$dir/$tarball.part" "$url"
    local got; got="$(sha256 "$dir/$tarball.part")"
    if [ "$got" != "$sum" ]; then
      # The bad download stays as $tarball.part; the next run's curl overwrites it.
      echo "zig checksum mismatch: got $got, want $sum ($dir/$tarball.part)" >&2
      exit 1
    fi
    # The checked tarball is kept beside the toolchain (nothing here is deleted).
    mv "$dir/$tarball.part" "$dir/$tarball"
    tar -xJf "$dir/$tarball" -C "$dir"
  fi
  echo "$dir/${tarball%.tar.xz}/zig"
}

checkout
[ "$mode" = apply ] && { echo "$SRC_DIR"; exit 0; }

ZIG="$(zig_bin)"
log "zig $("$ZIG" version)"

# zig's own downloads fail on some build machines (no root certificates for its TLS)
# and behind proxies: fetch the dependencies with curl into zig-pkg/.
python3 "$ROOT/apple/scripts/ghostty-deps.py" "$SRC_DIR"

cd "$SRC_DIR"
if [ "$mode" = test ]; then
  # app-runtime=none: no GUI toolkit needed. No themes: not needed by tests.
  exec "$ZIG" build test -Dapp-runtime=none -Demit-themes=false -Dtest-filter="$filter"
fi

[ "$(uname -s)" = Darwin ] || { echo "the xcframework builds on macOS only (use --apply-only or --test)" >&2; exit 1; }
# xcrun caches where it found each tool per SDK (in $TMPDIR): a lookup made
# before the Metal toolchain was installed keeps answering Xcode's stub, which
# fails with "missing Metal Toolchain" (seen for iphoneos only). Start from a
# fresh cache.
xcrun --kill-cache >/dev/null 2>&1 || true
xcrun -sdk macosx metal --version >/dev/null 2>&1 || {
  echo "the Metal toolchain is missing (xcrun metal): xcodebuild -downloadComponent MetalToolchain" >&2; exit 1; }
# i18n off: Ghostty's own UI strings are not used (and msgfmt is not on the Mac).
# native-ios (patch 0004): the native macOS slice plus iOS device and simulator.
# Not set: native-ios when this Mac can build the iOS slices (the iOS SDK and
# the Metal toolchain for iOS, which Xcode installs separately), else native
# (macOS only) with a note: a Mac without the iOS toolchain still gets the
# Mac app's terminal. Set explicitly, a missing toolchain is an error.
ios_ok() {
  xcrun -sdk iphoneos --show-sdk-path >/dev/null 2>&1 && xcrun -sdk iphoneos metal --version >/dev/null 2>&1
}
if [ -n "${GHOSTTYKIT_TARGET:-}" ]; then
  target="$GHOSTTYKIT_TARGET"
  if [ "$target" = native-ios ] && ! ios_ok; then
    echo "the iOS SDK or its Metal toolchain is missing (xcrun -sdk iphoneos metal); GHOSTTYKIT_TARGET=native builds macOS only" >&2; exit 1
  fi
elif ios_ok; then
  target=native-ios
else
  target=native
  log "no iOS toolchain on this Mac (xcrun -sdk iphoneos metal fails): building macOS only (native); the iPhone/iPad app needs native-ios"
fi
log "building GhosttyKit.xcframework (ReleaseFast, $target)"
# -Dsentry=false: no Ghostty in-process crash handler writing crash files into Ghostty's state/cache dirs.
"$ZIG" build \
  -Doptimize=ReleaseFast \
  -Demit-xcframework=true \
  -Demit-macos-app=false \
  -Dxcframework-target="$target" \
  -Di18n=false \
  -Dsentry=false
# The default output's previous copy is removed by its literal path from the checked
# repository root; under GHOSTTYKIT_DIR it does not exist (checked at the start).
if [ -z "${GHOSTTYKIT_DIR:-}" ]; then
  (cd "$ROOT" && [ -f third_party/ghostty.pin ] && rm -rf apple/build/GhosttyKit.xcframework)
fi
cp -R "$SRC_DIR/macos/GhosttyKit.xcframework" "$OUT"
# Headers in a GhosttyKit/ subdirectory: SwiftPM copies every binary target's
# headers into one include/ directory, where a second top-level
# module.modulemap (YahuiFFI's) would collide. Clang finds <Name>/module.modulemap.
for h in "$OUT"/*/Headers; do
  mkdir "$h/GhosttyKit"
  for f in "$h"/*; do [ -f "$f" ] && mv "$f" "$h/GhosttyKit/"; done
done
log "wrote $OUT"
