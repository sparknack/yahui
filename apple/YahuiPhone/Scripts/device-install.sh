#!/bin/bash
# Builds Yahui for the iPhone connected to this Mac, signed with your own
# Apple developer team (a free Apple ID works), installs it and launches it.
# Run it again to reinstall, e.g. when a free account's 7-day signature has
# expired. The project's own builds go through TestFlight instead; this is
# for building it yourself.
#
#   apple/YahuiPhone/Scripts/device-install.sh [TEAM_ID]
#
# The team: the argument, else $DEVELOPMENT_TEAM, else DEVELOPMENT_TEAM in
# apple/YahuiPhone/Signing.local.xcconfig (git-ignored). Xcode must be
# signed in to your Apple ID (Xcode › Settings › Accounts); the first run
# creates your development certificate and registers this iPhone and the
# app id under your account: YAHUI_BUNDLE_ID from Signing.local.xcconfig,
# else local.yahui.phone.<team id> (dev.yahui.ios belongs to the project's
# team). Needs the xcframeworks with iOS device slices: YahuiFFI from
# apple/scripts/build-rust-apple.sh --ios, GhosttyKit from
# GHOSTTYKIT_TARGET=native-ios apple/scripts/build-ghosttykit.sh (its output
# copied into apple/Packages/YahuiApp; README.md). Prints no team id or Apple ID.
set -euo pipefail
here="$(cd "$(dirname "$0")/.." && pwd)"
team="${1:-${DEVELOPMENT_TEAM:-}}"
local_cfg="$here/Signing.local.xcconfig"
if [ -z "$team" ] && [ -f "$local_cfg" ]; then
  team="$(sed -n 's/^[[:space:]]*DEVELOPMENT_TEAM[[:space:]]*=[[:space:]]*\([A-Z0-9]*\).*/\1/p' "$local_cfg" | tail -1)"
fi
[ -n "$team" ] || { echo "No team: pass your team id, or put DEVELOPMENT_TEAM = <id> in $local_cfg" >&2; exit 2; }
bundle_id=""
[ -f "$local_cfg" ] && bundle_id="$(sed -n 's/^[[:space:]]*YAHUI_BUNDLE_ID[[:space:]]*=[[:space:]]*\([A-Za-z0-9.-]*\).*/\1/p' "$local_cfg" | tail -1)"
bundle_id="${bundle_id:-local.yahui.phone.$team}"

# Scratch: the fixed /tmp/yahui-device-install, made fresh and removed by that literal path.
rm -rf /tmp/yahui-device-install
mkdir /tmp/yahui-device-install
trap 'rm -rf /tmp/yahui-device-install' EXIT
# The iPhone: the first iOS device paired with this Mac.
xcrun devicectl list devices --json-output /tmp/yahui-device-install/devices.json > /dev/null
device="$(python3 - /tmp/yahui-device-install/devices.json <<'PY'
import json, sys
for d in json.load(open(sys.argv[1])).get("result", {}).get("devices", []):
    hp, cp = d.get("hardwareProperties", {}), d.get("connectionProperties", {})
    if hp.get("platform") == "iOS" and cp.get("pairingState") == "paired":
        print(d["identifier"]); break
PY
)"
[ -n "$device" ] || { echo "No paired iPhone: connect it with a cable, unlock it and tap Trust This Computer." >&2; exit 3; }

python3 "$here/gen-project.py" > /dev/null
dd="${YAHUI_PHONE_BUILD:-$here/../build/phone-device}"
echo "building (Release, signed with your team)…"
xcodebuild build -quiet -project "$here/YahuiPhone.xcodeproj" -scheme YahuiPhone \
  -sdk iphoneos -destination "generic/platform=iOS" -configuration Release -derivedDataPath "$dd" \
  DEVELOPMENT_TEAM="$team" YAHUI_BUNDLE_ID="$bundle_id" -allowProvisioningUpdates -allowProvisioningDeviceRegistration
app="$dd/Build/Products/Release-iphoneos/YahuiPhone.app"
bundle="$(/usr/libexec/PlistBuddy -c "Print :CFBundleIdentifier" "$app/Info.plist")"
echo "installing…"
xcrun devicectl device install app --device "$device" "$app" > /dev/null
echo "launching…"
xcrun devicectl device process launch --device "$device" "$bundle" > /dev/null \
  || echo "Installed. If it did not open: on the iPhone, Settings › General › VPN & Device Management › trust your developer app, then open Yahui."
echo "done"
