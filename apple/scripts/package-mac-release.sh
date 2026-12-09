#!/bin/bash
# Builds Yahui-<version>.dmg on a Mac: Yahui.app (release, bundle id dev.yahui.mac) with its own hub
# (the macOS yahui-gateway in Contents/Helpers) and the Linux gateways it uploads to Linux machines
# (Contents/Resources/remote), plus a shortcut to /Applications.
#
#   apple/scripts/package-mac-release.sh --linux-gateways DIR [--out DIR] [--config FILE] [--app-only]
#   apple/scripts/package-mac-release.sh --from-app APP [--out DIR] [--config FILE]
#
# DIR holds yahui-gateway-linux-x86_64, yahui-gateway-linux-aarch64,
# SHA256SUMS and BUILD_NUMBER from scripts/build-linux-gateways.sh, built from
# the same commit (checked: their version line and build number must be this
# build's).
# Needs GhosttyKit.xcframework in apple/Packages/YahuiApp (apple/scripts/build-ghosttykit.sh
# builds it into apple/build/; copy it there), YahuiFFI.xcframework in apple/Packages/YahuiKit
# (apple/scripts/build-rust-apple.sh), Xcode (DEVELOPER_DIR) and Rust.
#
# Signature: with --config (the release configuration apple/scripts/sign-mac-app.sh reads), the app and the
# image are signed with the team's Developer ID, notarized and stapled (apple/scripts/sign-mac-app.sh);
# without it, ad hoc (macOS then asks again for every
# privacy permission after each update, and a downloaded copy needs Open Anyway).
# --app-only: stop after the app, <out>/Yahui.app (signed as above), no image. Signing needs the
# login's own HOME (the keychain search list); a test environment's HOME builds ad hoc only.
# --from-app APP: nothing is built; APP (a Yahui.app made by --app-only without --config, of this
# version) is copied, signed as above and put into the image. The release workflow builds without
# secrets and signs in a second job this way (apple/scripts/release-mac.sh).
#
# Version: apple/VERSION. Commit: YAHUI_COMMIT, else git rev-parse (a source
# tarball has no .git: pass it). Build number (the app's CFBundleVersion and
# every gateway's, UTC YYYYMMDD.HHMM): YAHUI_BUILD_NUMBER, else DIR/BUILD_NUMBER
# (when the Linux gateways were built). Output: <out>/Yahui-<version>.dmg and
# <out>/Yahui-<version>.dmg.sha256 (default out: the current directory); a dmg of the same
# version there is overwritten (hdiutil -ov). Nothing in <out> is deleted: --app-only refuses
# to start while <out>/Yahui.app exists. Scratch: the fixed /tmp/yahui-package-mac-release,
# made fresh and removed by that literal path.
# Never installs anything and never touches ~/Library/Application Support/Yahui.
# Creates no git tag and no GitHub release (done separately).
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
linux="" out="$PWD" config="" app_only=0 from_app=""
while [ $# -gt 0 ]; do
  case "$1" in
    --linux-gateways) linux="$2"; shift 2 ;;
    --from-app) from_app="$2"; shift 2 ;;
    --out) out="$2"; shift 2 ;;
    --config) config="$2"; shift 2 ;;
    --app-only) app_only=1; shift ;;
    *) echo "unknown argument $1" >&2; exit 2 ;;
  esac
done
usage="usage: $0 --linux-gateways DIR [--out DIR] [--config FILE] [--app-only] | --from-app APP [--out DIR] [--config FILE]"
{ [ -n "$linux" ] && [ -z "$from_app" ]; } || { [ -z "$linux" ] && [ -n "$from_app" ] && [ "$app_only" = 0 ]; } \
  || { echo "$usage" >&2; exit 2; }
[ "$(uname -s)" = Darwin ] || { echo "this runs on a Mac" >&2; exit 2; }
[ "$app_only" = 0 ] || [ ! -e "$out/Yahui.app" ] || { echo "$out/Yahui.app exists: remove it or choose another --out" >&2; exit 2; }

version="$(cat "$root/apple/VERSION")"
rm -rf /tmp/yahui-package-mac-release
mkdir /tmp/yahui-package-mac-release
trap 'rm -rf /tmp/yahui-package-mac-release' EXIT
stage=/tmp/yahui-package-mac-release
mkdir -p "$stage/root"

if [ -n "$from_app" ]; then
  [ -f "$from_app/Contents/Info.plist" ] || { echo "$from_app is not an app" >&2; exit 1; }
  v="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$from_app/Contents/Info.plist")"
  [ "$v" = "$version" ] || { echo "$from_app is version $v, not $version (apple/VERSION)" >&2; exit 1; }
  echo "Yahui $version build $(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$from_app/Contents/Info.plist") from $from_app"
  ditto "$from_app" "$stage/root/Yahui.app"
else
commit="${YAHUI_COMMIT:-$(git -C "$root" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)}"
line="$version ($commit)"
build="${YAHUI_BUILD_NUMBER:-$(cat "$linux/BUILD_NUMBER" 2>/dev/null || true)}"
[[ "$build" =~ ^[0-9]{8}\.[0-9]{4}$ ]] || { echo "no build number: set YAHUI_BUILD_NUMBER or rebuild the Linux gateways ($linux/BUILD_NUMBER)" >&2; exit 1; }
echo "Yahui $line build $build"

# The Linux gateways: present, intact, of this build.
for arch in x86_64 aarch64; do
  f="$linux/yahui-gateway-linux-$arch"
  [ -f "$f" ] || { echo "missing $f (scripts/build-linux-gateways.sh)" >&2; exit 1; }
  grep -aqF "$line" "$f" || { echo "$f is not of $line" >&2; exit 1; }
  grep -aqF "yahui-build-number=$build" "$f" || { echo "$f is not of build $build" >&2; exit 1; }
done
(cd "$linux" && shasum -a 256 -c SHA256SUMS)

# The Mac's own gateway (the app's hub), release, this version.
export CARGO_PROFILE_RELEASE_STRIP=true CARGO_INCREMENTAL=0
target="${CARGO_TARGET_DIR:-$root/core/target}"
(cd "$root/core" && YAHUI_VERSION="$version" YAHUI_COMMIT="$commit" YAHUI_BUILD_NUMBER="$build" cargo build --release --locked -p yahui-gateway --bin yahui-gateway)
gw="$target/release/yahui-gateway"
"$gw" --version | grep -qF "$line" || { echo "the macOS gateway is not of $line" >&2; exit 1; }
"$gw" build-info | grep -qF "\"build_number\":\"$build\"" || { echo "the macOS gateway is not of build $build" >&2; exit 1; }

python3 "$root/scripts/apple-mac-package.py" -c release --out "$stage/root/Yahui.app" --bundle-id dev.yahui.mac \
  --scratch-path "${YAHUI_SWIFT_SCRATCH:-$root/apple/build/swift-release}" \
  --version "$version" --commit "$commit" --build-number "$build" --gateway "$gw" --remote-payloads "$linux"
# Readable and runnable by every user of the Mac (each OS user runs their
# own Yahui), whatever the umask of the build was (a umask of 077
# once made the image's app 0700).
chmod -R u+rwX,go+rX,go-w "$stage/root/Yahui.app"
fi
if [ -n "$config" ]; then
  "$root/apple/scripts/sign-mac-app.sh" --config "$config" "$stage/root/Yahui.app"
else
  codesign --verify --deep --strict "$stage/root/Yahui.app"
fi
mkdir -p "$out"
if [ "$app_only" = 1 ]; then
  ditto "$stage/root/Yahui.app" "$out/Yahui.app"
  echo "$out/Yahui.app"
  exit 0
fi
ln -s /Applications "$stage/root/Applications"

dmg="$out/Yahui-$version.dmg"
hdiutil create -quiet -volname "Yahui $version" -srcfolder "$stage/root" -fs HFS+ -format UDZO -ov "$dmg"
hdiutil verify -quiet "$dmg"
[ -z "$config" ] || "$root/apple/scripts/sign-mac-app.sh" --config "$config" "$dmg"
(cd "$out" && shasum -a 256 "Yahui-$version.dmg" > "Yahui-$version.dmg.sha256")
size="$(stat -f %z "$dmg")"
echo "$dmg  $((size / 1024 / 1024)) MB ($size bytes)"
cat "$out/Yahui-$version.dmg.sha256"
