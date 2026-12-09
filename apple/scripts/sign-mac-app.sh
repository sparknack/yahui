#!/bin/bash
# Signs the Mac app (or its disk image) with the team's Developer ID Application certificate, has
# Apple notarize it and staples the ticket. macOS then opens it without a warning, and the privacy
# permissions given to it (the Documents folder and the like) outlive updates: macOS ties them to the
# signature's team and identifier, which every release keeps, where an ad-hoc signature is one
# build's hash.
#
#   apple/scripts/sign-mac-app.sh --config FILE [--no-notarize] Yahui.app|Yahui-<version>.dmg
#
# An app: its helper Contents/Helpers/yahui-gateway first (the hub; the same file becomes this Mac's
# source in ~/.yahui and the gateway of other Macs reached over ssh), with the fixed identifier
# dev.yahui.gateway, Sparkle.framework when the app carries it (its programs inside out), then the
# app itself (dev.yahui.mac, from Info.plist); all with the hardened runtime and a secure timestamp,
# no entitlements of Yahui's own. A disk image: signed as it is. Then notarytool
# with the App Store Connect API key (waits for Apple's answer, about a minute to a few), stapler,
# and Gatekeeper's own check.
#
# FILE: the release configuration, a shell file that sets YAHUI_MAC_IDENTITY, the signing keychain
# (YAHUI_KEYCHAIN, YAHUI_KEYCHAIN_PASSWORD_FILE) and the App Store Connect API key (YAHUI_ASC_KEY,
# YAHUI_ASC_KEY_ID, YAHUI_ASC_ISSUER). Works over plain ssh (the keychain's password is known).
# Prints no team id, key id or issuer. Notarization's report, when Apple refuses: notary-log.json
# next to the input.
set -euo pipefail
config="" target="" notarize=1
while [ $# -gt 0 ]; do
  case "$1" in
    --config) config="$2"; shift 2 ;;
    --no-notarize) notarize=0; shift ;;
    -*) echo "unknown argument $1" >&2; exit 2 ;;
    *) target="$1"; shift ;;
  esac
done
[ -n "$config" ] && [ -e "$target" ] || { echo "usage: $0 --config FILE [--no-notarize] Yahui.app|Yahui.dmg" >&2; exit 2; }
# shellcheck disable=SC1090
. "$config"
for v in YAHUI_MAC_IDENTITY YAHUI_KEYCHAIN YAHUI_KEYCHAIN_PASSWORD_FILE YAHUI_ASC_KEY YAHUI_ASC_KEY_ID YAHUI_ASC_ISSUER; do
  [ -n "${!v:-}" ] || { echo "$v is not set in $config" >&2; exit 2; }
done
target="$(cd "$(dirname "$target")" && pwd)/$(basename "$target")"
# The signing keychain must be in this login's search list: with another
# HOME (a test environment) security sees no search list, and codesign finds no identity.
security list-keychains -d user | grep -qF "$(basename "$YAHUI_KEYCHAIN")" \
  || { echo "the signing keychain is not in this HOME's keychain search list: run with the login's own HOME" >&2; exit 2; }
security unlock-keychain -p "$(cat "$YAHUI_KEYCHAIN_PASSWORD_FILE")" "$YAHUI_KEYCHAIN"
sign() { codesign --force --timestamp --keychain "$YAHUI_KEYCHAIN" --sign "$YAHUI_MAC_IDENTITY" "$@"; }
# What codesign says of a file: the Developer ID chain, the runtime flag, the identifier.
check() {
  local d
  d="$(codesign -dvv "$1" 2>&1)"
  grep -q '^Authority=Developer ID Application' <<<"$d" || { echo "$1: not signed with Developer ID" >&2; exit 1; }
  if [ "${2:-}" ]; then
    grep -qE '^CodeDirectory .*flags=.*runtime' <<<"$d" || { echo "$1: no hardened runtime" >&2; exit 1; }
    grep -qxF "Identifier=$2" <<<"$d" || { echo "$1: identifier is not $2" >&2; exit 1; }
  fi
}

case "$target" in
  *.app)
    id="$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$target/Contents/Info.plist")"
    [ "$id" = dev.yahui.mac ] || { echo "$target is $id, not dev.yahui.mac (scripts/apple-mac-package.py --bundle-id dev.yahui.mac)" >&2; exit 1; }
    helper="$target/Contents/Helpers/yahui-gateway"
    if [ -f "$helper" ]; then
      sign --options runtime --identifier dev.yahui.gateway "$helper"
      check "$helper" dev.yahui.gateway
    fi
    # Sparkle (the app's updater): its nested programs inside out, then the framework; the
    # downloader keeps its own entitlements. Notarization takes only code signed this way.
    fw="$target/Contents/Frameworks/Sparkle.framework"
    if [ -d "$fw" ]; then
      for x in XPCServices/Installer.xpc XPCServices/Downloader.xpc Autoupdate Updater.app; do
        [ -e "$fw/Versions/B/$x" ] || continue
        if [ "$x" = XPCServices/Downloader.xpc ]; then
          sign --options runtime --preserve-metadata=entitlements "$fw/Versions/B/$x"
        else
          sign --options runtime "$fw/Versions/B/$x"
        fi
      done
      sign --options runtime "$fw"
      check "$fw"
    fi
    sign --options runtime "$target"
    codesign --verify --deep --strict "$target"
    check "$target" dev.yahui.mac
    echo "signed: $(basename "$target") (Developer ID, hardened runtime)" ;;
  *.dmg)
    sign "$target"
    codesign --verify "$target"
    check "$target"
    echo "signed: $(basename "$target") (Developer ID)" ;;
  *) echo "$target: neither an app nor a disk image" >&2; exit 2 ;;
esac
[ "$notarize" = 1 ] || exit 0

# Scratch: the fixed /tmp/yahui-sign-mac-app, made fresh and removed by that literal path.
rm -rf /tmp/yahui-sign-mac-app
mkdir /tmp/yahui-sign-mac-app
trap 'rm -rf /tmp/yahui-sign-mac-app' EXIT
tmp=/tmp/yahui-sign-mac-app
upload="$target"
if [ "${target%.app}" != "$target" ]; then
  upload="$tmp/$(basename "$target" .app).zip"
  ditto -c -k --keepParent "$target" "$upload"
fi
auth=(--key "$YAHUI_ASC_KEY" --key-id "$YAHUI_ASC_KEY_ID" --issuer "$YAHUI_ASC_ISSUER")
echo "notarizing $(basename "$target")…"
xcrun notarytool submit "$upload" "${auth[@]}" --wait --timeout 45m --output-format json > "$tmp/submit.json" || true
read -r status sub <<<"$(python3 -c 'import json, sys; j = json.load(open(sys.argv[1])); print(j.get("status", "none"), j.get("id", "none"))' "$tmp/submit.json" 2>/dev/null || echo "unreadable none")"
echo "notarization: $status"
if [ "$status" != Accepted ]; then
  if [ "$sub" != none ]; then
    xcrun notarytool log "$sub" "${auth[@]}" "$(dirname "$target")/notary-log.json" > /dev/null 2>&1 || true
    echo "Apple's report: $(dirname "$target")/notary-log.json" >&2
  fi
  exit 1
fi
xcrun stapler staple -q "$target"
xcrun stapler validate -q "$target"
if [ "${target%.app}" != "$target" ]; then
  spctl --assess --type execute -vv "$target" 2>&1 | grep -q 'source=Notarized Developer ID' \
    || { echo "Gatekeeper does not take $target as notarized" >&2; exit 1; }
else
  spctl --assess --type open --context context:primary-signature -vv "$target" 2>&1 | grep -q 'source=Notarized Developer ID' \
    || { echo "Gatekeeper does not take $target as notarized" >&2; exit 1; }
fi
echo "notarized and stapled: $(basename "$target")"
