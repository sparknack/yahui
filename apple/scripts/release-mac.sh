#!/bin/bash
# The Mac release in the steps the release workflow (.github/workflows/mac-release.yml) runs. Each
# step also runs by hand on an Apple-silicon Mac, so the workflow does nothing a Mac cannot repeat.
#
#   apple/scripts/release-mac.sh check TAG          TAG is v<apple/VERSION>; release-notes/TAG.md exists
#   apple/scripts/release-mac.sh prereqs            installs what the build needs that a fresh macOS
#                                                   runner lacks: the pinned Rust, the Metal toolchain
#   apple/scripts/release-mac.sh cache-keys         the build caches' keys, as name=value lines
#   apple/scripts/release-mac.sh build OUT          the build, no secrets: OUT/Yahui.app.tar (the app,
#                                                   ad hoc), OUT/Yahui-<version>.dmg and .sha256 (ad hoc)
#   apple/scripts/release-mac.sh keychain-setup     the signing configuration from the secrets
#   apple/scripts/release-mac.sh sign APP_TAR OUT   Developer ID, notarized, stapled: OUT/app/Yahui.app,
#                                                   OUT/Yahui-<version>.dmg and .sha256
#   apple/scripts/release-mac.sh appcast APP DMG OUT   the Sparkle signature of DMG, OUT/appcast.xml
#                                                   and OUT/release-notes.md (the GitHub release's text:
#                                                   release-notes/v<version>.md, the image's SHA-256)
#   apple/scripts/release-mac.sh keychain-cleanup   deletes the signing keychain and its files
#
# OUT must not exist (each step writes a fresh directory; nothing in it is deleted).
#
# build: one build number for everything (YAHUI_BUILD_NUMBER, default now, UTC YYYYMMDD.HHMM),
# scripts/build-linux-gateways.sh, apple/scripts/build-rust-apple.sh (macOS only),
# apple/scripts/build-ghosttykit.sh (macOS only; into OUT/ghosttykit, copied into
# apple/Packages/YahuiApp, which must not hold one yet), then
# apple/scripts/package-mac-release.sh --app-only and --from-app. Rust: the version
# scripts/build-linux-gateways.sh pins. Xcode: DEVELOPER_DIR.
# GHOSTTYKIT_CACHE (optional): a directory with GhosttyKit.xcframework and GhosttyKit.key. When the
# key is cache-keys' ghosttykit (the Ghostty pin, the patches, the build scripts, Xcode, the SDK,
# the Metal toolchain), that xcframework is used and GhosttyKit is not built; when the directory
# does not exist, the one built here is copied into it with its key; a directory with another key
# is left as it is (and not used).
#
# cache-keys (for the release workflow's caches, docs/06-release/06.04-release-workflow.md):
# rust, linux_tools (Rust, Zig and cargo-zigbuild of the Linux gateways), xcode (Xcode, the macOS
# SDK and the Metal toolchain), ghostty_zig, ghostty_deps (the Ghostty pin, the patches,
# ghostty-deps.py) and ghosttykit. Needs what prereqs installs.
#
# keychain-setup reads the secrets from the environment: MACOS_DEVID_P12_BASE64,
# MACOS_DEVID_P12_PASSWORD, MACOS_TEAM_ID, ASC_KEY_ID, ASC_ISSUER_ID, ASC_KEY_P8_BASE64. It makes
# the fixed /private/tmp/yahui-release-signing (refused if it exists): a keychain with a random
# password, the Developer ID identity of that team imported into it and added to the user's
# keychain search list, the API key, and release.env, the signing configuration of
# apple/scripts/sign-mac-app.sh. Meant for a disposable machine (the release workflow's runner); on
# your own Mac use the signing configuration of docs/06-release/06.03-apple-signing.md instead.
# keychain-cleanup removes the keychain (security delete-keychain) and the directory, both by
# that literal path.
#
# appcast reads the Sparkle private key from SPARKLE_ED_PRIVATE_KEY (the file `generate_keys -x`
# writes), checks that it belongs to the app's SUPublicEDKey (scripts/sparkle-key-check.py) and
# passes it to sign_update on standard input, never in a file or an argument. Sparkle's
# tools: release SPARKLE_VERSION, checked by SHA-256, cached in YAHUI_BUILD_CACHE (default build/).
# The previous items come from the published feed
# https://github.com/<GITHUB_REPOSITORY>/releases/latest/download/appcast.xml (none yet: a new feed).
# Prints no secret, team id, key id or issuer.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
SPARKLE_VERSION=2.10.1
SPARKLE_SHA256=1a856d2a9edb8e628de88121d7be04cf0e2167f8641650b78fca00b14244cf27
REPO="${GITHUB_REPOSITORY:-zhengbuqian/yahui}"
SIGNING=/private/tmp/yahui-release-signing

die() { echo "release-mac.sh: $*" >&2; exit 1; }
version() { cat "$root/apple/VERSION"; }
plist() { /usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist"; }
# The Rust release scripts/build-linux-gateways.sh pins (one definition).
rust_version() { linux_pin RUST; }
linux_pin() { sed -n "s/^$1=\\([0-9.]*\\)\$/\\1/p" "$root/scripts/build-linux-gateways.sh"; }
hash16() { shasum -a 256 | cut -c1-16; }
# The release is the Mac app: GhosttyKit for macOS only.
GK_TARGET=native
xcode_id() {  # Xcode, the macOS SDK, the Metal toolchain (its first line: the later ones name a mount point)
  xcodebuild -version
  xcrun -sdk macosx --show-sdk-version
  { xcrun -sdk macosx metal --version 2>/dev/null || true; } | head -n 1
}
# Everything a GhosttyKit.xcframework of this build is made from, as one hash.
ghosttykit_key() {
  {
    echo "target $GK_TARGET $(uname -m)"
    cat "$root/third_party/ghostty.pin" "$root"/apple/ghostty/patches/*.patch \
      "$root/apple/scripts/build-ghosttykit.sh" "$root/apple/scripts/ghostty-deps.py"
    xcode_id
  } | hash16
}
fresh() {  # fresh DIR: DIR must not exist; made; its absolute path printed
  [ ! -e "$1" ] || die "$1 exists: choose a new directory"
  mkdir -p "$1"
  (cd "$1" && pwd)
}

cmd_check() {
  local tag="$1" v
  v="$(version)"
  [ "$tag" = "v$v" ] || die "the tag $tag is not v$v (apple/VERSION)"
  [ -s "$root/release-notes/$tag.md" ] || die "release-notes/$tag.md is missing"
  echo "tag $tag = apple/VERSION; release-notes/$tag.md"
}

cmd_prereqs() {
  local rust
  rust="$(rust_version)"
  [ -n "$rust" ] || die "no RUST= in scripts/build-linux-gateways.sh"
  [ -n "${DEVELOPER_DIR:-}" ] && [ -d "$DEVELOPER_DIR" ] \
    || die "DEVELOPER_DIR (${DEVELOPER_DIR:-unset}) is not an Xcode; installed: $(ls -d /Applications/Xcode*.app 2>/dev/null | tr '\n' ' ')"
  xcodebuild -version | head -n 1
  xcrun --kill-cache >/dev/null 2>&1 || true
  if ! xcrun -sdk macosx metal --version >/dev/null 2>&1; then
    echo "installing the Metal toolchain"
    xcodebuild -downloadComponent MetalToolchain
    xcrun --kill-cache >/dev/null 2>&1 || true
    xcrun -sdk macosx metal --version >/dev/null 2>&1 || die "the Metal toolchain is still missing (xcrun metal)"
  fi
  # zig unpacks Ghostty's .tar.zst dependencies with zstd from PATH.
  command -v zstd >/dev/null || die "zstd is not on PATH"
  grep -q "^$rust" <<<"$(rustup toolchain list)" || rustup toolchain install --profile minimal "$rust"
  rustup target add --toolchain "$rust" aarch64-apple-darwin >/dev/null
  echo "Rust $rust; $(command -v zstd); $(python3 --version)"
}

cmd_cache_keys() {
  local rust zig zigbuild
  rust="$(rust_version)" zig="$(linux_pin ZIG)" zigbuild="$(linux_pin ZIGBUILD)"
  [ -n "$rust" ] && [ -n "$zig" ] && [ -n "$zigbuild" ] || die "no RUST=, ZIG= or ZIGBUILD= in scripts/build-linux-gateways.sh"
  echo "rust=$rust"
  echo "linux_tools=rust$rust-zig$zig-zigbuild$zigbuild"
  echo "xcode=$(xcode_id | hash16)"
  echo "ghostty_zig=$(. "$root/third_party/ghostty.pin" && echo "$ZIG_VERSION")"
  echo "ghostty_deps=$(
    { sed -n 's/^GHOSTTY_COMMIT=//p' "$root/third_party/ghostty.pin"
      cat "$root"/apple/ghostty/patches/*.patch "$root/apple/scripts/ghostty-deps.py"; } | hash16)"
  echo "ghosttykit=$(ghosttykit_key)"
}

# ghosttykit OUT: GhosttyKit.xcframework into apple/Packages/YahuiApp, from GHOSTTYKIT_CACHE when
# its key is this build's, else built into OUT/ghosttykit (and then kept in GHOSTTYKIT_CACHE).
ghosttykit() {
  local out="$1" cache="${GHOSTTYKIT_CACHE:-}" key
  key="$(ghosttykit_key)"
  if [ -n "$cache" ] && [ -f "$cache/GhosttyKit.key" ] && [ "$(cat "$cache/GhosttyKit.key")" = "$key" ] \
      && [ -f "$cache/GhosttyKit.xcframework/Info.plist" ]; then
    echo "GhosttyKit $key from $cache (not built)"
    ditto "$cache/GhosttyKit.xcframework" "$root/apple/Packages/YahuiApp/GhosttyKit.xcframework"
    return
  fi
  GHOSTTYKIT_DIR="$out/ghosttykit" GHOSTTYKIT_TARGET="$GK_TARGET" "$root/apple/scripts/build-ghosttykit.sh"
  ditto "$out/ghosttykit/GhosttyKit.xcframework" "$root/apple/Packages/YahuiApp/GhosttyKit.xcframework"
  [ -n "$cache" ] || return 0
  if [ -e "$cache" ]; then
    echo "$cache holds no GhosttyKit of this build's key $key: left as it is"
    return
  fi
  mkdir -p "$cache"
  ditto "$out/ghosttykit/GhosttyKit.xcframework" "$cache/GhosttyKit.xcframework"
  # The key last: a directory without it is never used.
  echo "$key" > "$cache/GhosttyKit.key"
  echo "GhosttyKit $key kept in $cache"
}

cmd_build() {
  local out v
  out="$(fresh "$1")"
  v="$(version)"
  [ ! -e "$root/apple/Packages/YahuiApp/GhosttyKit.xcframework" ] \
    || die "apple/Packages/YahuiApp/GhosttyKit.xcframework exists: build from a fresh checkout"
  export RUSTUP_TOOLCHAIN
  RUSTUP_TOOLCHAIN="$(rust_version)"
  export YAHUI_BUILD_NUMBER="${YAHUI_BUILD_NUMBER:-$(date -u +%Y%m%d.%H%M)}"
  export YAHUI_COMMIT="${YAHUI_COMMIT:-$(git -C "$root" rev-parse --short=12 HEAD)}"
  echo "== Yahui $v ($YAHUI_COMMIT) build $YAHUI_BUILD_NUMBER"
  echo "== Linux gateways"
  bash "$root/scripts/build-linux-gateways.sh" "$out/linux"
  echo "== YahuiFFI.xcframework"
  "$root/apple/scripts/build-rust-apple.sh"
  echo "== GhosttyKit.xcframework"
  ghosttykit "$out"
  echo "== Yahui.app"
  "$root/apple/scripts/package-mac-release.sh" --linux-gateways "$out/linux" --out "$out/app" --app-only
  [ "$(plist "$out/app/Yahui.app" CFBundleVersion)" = "$YAHUI_BUILD_NUMBER" ] || die "the app's CFBundleVersion is not $YAHUI_BUILD_NUMBER"
  tar -C "$out/app" -cf "$out/Yahui.app.tar" Yahui.app
  echo "== Yahui-$v.dmg (ad hoc)"
  "$root/apple/scripts/package-mac-release.sh" --from-app "$out/app/Yahui.app" --out "$out"
}

cmd_keychain_setup() {
  local v kc pw id
  for v in MACOS_DEVID_P12_BASE64 MACOS_DEVID_P12_PASSWORD MACOS_TEAM_ID ASC_KEY_ID ASC_ISSUER_ID ASC_KEY_P8_BASE64; do
    [ -n "${!v:-}" ] || die "$v is not set (a secret of the release environment)"
  done
  [ ! -e /private/tmp/yahui-release-signing ] || die "$SIGNING exists: keychain-cleanup first"
  umask 077
  mkdir /private/tmp/yahui-release-signing
  kc="$SIGNING/signing.keychain-db"
  openssl rand -hex 32 > "$SIGNING/keychain-password"
  pw="$(cat "$SIGNING/keychain-password")"
  printf '%s' "$MACOS_DEVID_P12_BASE64" | base64 --decode > "$SIGNING/developer-id.p12"
  printf '%s' "$ASC_KEY_P8_BASE64" | base64 --decode > "$SIGNING/AuthKey.p8"
  security create-keychain -p "$pw" "$kc"
  security set-keychain-settings "$kc"
  security unlock-keychain -p "$pw" "$kc"
  security import "$SIGNING/developer-id.p12" -k "$kc" -f pkcs12 -P "$MACOS_DEVID_P12_PASSWORD" -T /usr/bin/codesign >/dev/null
  rm -f /private/tmp/yahui-release-signing/developer-id.p12
  security set-key-partition-list -S apple-tool:,apple:,codesign: -s -k "$pw" "$kc" >/dev/null
  # Into the user's search list, after what is there (codesign and sign-mac-app.sh look there).
  local list=()
  while IFS= read -r v; do v="${v#"${v%%[![:space:]]*}"}"; v="${v#\"}"; list+=("${v%\"}"); done < <(security list-keychains -d user)
  security list-keychains -d user -s ${list[@]+"${list[@]}"} "$kc"
  id="$(awk -v t="($MACOS_TEAM_ID)\"" 'index($0, "\"Developer ID Application: ") && index($0, t) { print $2; exit }' \
    <<<"$(security find-identity -v -p codesigning "$kc")")"
  [ -n "$id" ] || die "the certificate holds no Developer ID Application identity of MACOS_TEAM_ID"
  {
    printf 'YAHUI_MAC_IDENTITY=%q\n' "$id"
    printf 'YAHUI_KEYCHAIN=%q\n' "$kc"
    printf 'YAHUI_KEYCHAIN_PASSWORD_FILE=%q\n' "$SIGNING/keychain-password"
    printf 'YAHUI_ASC_KEY=%q\n' "$SIGNING/AuthKey.p8"
    printf 'YAHUI_ASC_KEY_ID=%q\n' "$ASC_KEY_ID"
    printf 'YAHUI_ASC_ISSUER=%q\n' "$ASC_ISSUER_ID"
  } > "$SIGNING/release.env"
  echo "signing configuration: $SIGNING/release.env (Developer ID identity found)"
}

cmd_keychain_cleanup() {
  security delete-keychain /private/tmp/yahui-release-signing/signing.keychain-db 2>/dev/null || true
  rm -rf /private/tmp/yahui-release-signing
  echo "signing keychain removed"
}

cmd_sign() {
  local tar="$1" out
  [ -f "$tar" ] || die "no $tar"
  [ -f "$SIGNING/release.env" ] || die "no signing configuration: keychain-setup first"
  out="$(fresh "$2")"
  mkdir "$out/app"
  tar -C "$out/app" -xf "$tar"
  "$root/apple/scripts/package-mac-release.sh" --from-app "$out/app/Yahui.app" --out "$out" --config "$SIGNING/release.env"
  # The signed app, as it is in the image (for appcast's Info.plist values).
  mkdir "$out/signed"
  hdiutil attach -quiet -nobrowse -readonly -mountpoint "$out/mnt" "$out/Yahui-$(version).dmg"
  ditto "$out/mnt/Yahui.app" "$out/signed/Yahui.app"
  hdiutil detach -quiet "$out/mnt"
  grep -q '^Authority=Developer ID Application' <<<"$(codesign -dvv "$out/signed/Yahui.app" 2>&1)" || die "the image's app is not signed with Developer ID"
}

sparkle_tools() {  # prints the directory with sign_update
  local cache="${YAHUI_BUILD_CACHE:-$root/build}/sparkle-$SPARKLE_VERSION" got
  if [ ! -x "$cache/bin/sign_update" ]; then
    mkdir -p "$cache"
    curl -sSfL --retry 3 -o "$cache/Sparkle.tar.xz" \
      "https://github.com/sparkle-project/Sparkle/releases/download/$SPARKLE_VERSION/Sparkle-$SPARKLE_VERSION.tar.xz"
    got="$(shasum -a 256 "$cache/Sparkle.tar.xz" | cut -d' ' -f1)"
    # A bad download stays; the next run's curl overwrites it.
    [ "$got" = "$SPARKLE_SHA256" ] || die "Sparkle $SPARKLE_VERSION: SHA-256 $got, expected $SPARKLE_SHA256"
    tar -xJf "$cache/Sparkle.tar.xz" -C "$cache"
  fi
  echo "$cache/bin"
}

cmd_appcast() {
  local app="$1" dmg="$2" out v build sig code bin notes tag pkg pub prev=()
  [ -n "${SPARKLE_ED_PRIVATE_KEY:-}" ] || die "SPARKLE_ED_PRIVATE_KEY is not set (a secret of the release environment)"
  [ -f "$dmg" ] && [ -f "$app/Contents/Info.plist" ] || die "usage: appcast APP DMG OUT"
  out="$(fresh "$3")"
  v="$(plist "$app" CFBundleShortVersionString)"
  build="$(plist "$app" CFBundleVersion)"
  [ "$v" = "$(version)" ] || die "$app is version $v, not $(version)"
  tag="v$v"
  notes="$root/release-notes/$tag.md"
  if [ ! -s "$notes" ]; then
    # Only a trial gets here (a tag's run stops at check): its feed says so.
    echo "release-notes/$tag.md is missing: a trial feed"
    notes="$out/trial-notes.md"
    printf 'A trial build of %s, not a release.\n' "$v" > "$notes"
  fi
  # The app's Sparkle must be the release whose tools sign here.
  pkg="$(grep -h 'sparkle-project/Sparkle' "$root"/apple/Packages/*/Package.swift 2>/dev/null | grep -oE '[0-9]+\.[0-9]+\.[0-9]+' | head -n 1 || true)"
  [ -z "$pkg" ] || [ "$pkg" = "$SPARKLE_VERSION" ] || die "the app uses Sparkle $pkg; this script's tools are $SPARKLE_VERSION"
  # The key must be the one the app checks updates against (its SUPublicEDKey, from
  # apple/sparkle-public-key): a release signed with another key is refused by every installed copy.
  pub="$(plist "$app" SUPublicEDKey 2>/dev/null || true)"
  [ -n "$pub" ] || die "the app has no SUPublicEDKey (apple/sparkle-public-key): it would never update"
  printf '%s' "$SPARKLE_ED_PRIVATE_KEY" | python3 "$root/scripts/sparkle-key-check.py" "$pub" \
    || die "SPARKLE_ED_PRIVATE_KEY is not the private key of the app's SUPublicEDKey"
  bin="$(sparkle_tools)"
  sig="$(printf '%s' "$SPARKLE_ED_PRIVATE_KEY" | "$bin/sign_update" --ed-key-file - -p "$dmg")"
  [ -n "$sig" ] || die "sign_update gave no signature"
  code="$(curl -sSL --retry 3 -o "$out/previous-appcast.xml" -w '%{http_code}' \
    "https://github.com/$REPO/releases/latest/download/appcast.xml")" || die "the published feed cannot be read"
  case "$code" in
    200) prev=(--previous "$out/previous-appcast.xml") ;;
    404) echo "no published feed yet: a new one" ;;
    *) die "the published feed answered HTTP $code" ;;
  esac
  python3 "$root/scripts/sparkle-appcast.py" ${prev[@]+"${prev[@]}"} --repo "$REPO" --version "$v" --build "$build" \
    --minimum-system "$(plist "$app" LSMinimumSystemVersion)" --notes "$notes" \
    --file "$(basename "$dmg")" --length "$(stat -f %z "$dmg")" --signature "$sig" \
    --pub-date "$(LC_ALL=C date -u '+%a, %d %b %Y %H:%M:%S +0000')" > "$out/appcast.xml"
  # The feed itself signed as well (Sparkle embeds the signature in the file).
  printf '%s' "$SPARKLE_ED_PRIVATE_KEY" | "$bin/sign_update" --ed-key-file - "$out/appcast.xml" >/dev/null
  {
    cat "$notes"
    printf '\n---\n\n`%s` SHA-256 `%s` · build %s · commit `%s`\n' "$(basename "$dmg")" \
      "$(shasum -a 256 "$dmg" | cut -d' ' -f1)" "$build" "$(plist "$app" YahuiCommit)"
  } > "$out/release-notes.md"
  echo "$out/appcast.xml: Yahui $v build $build"
}

cmd="${1:-}"
[ $# -gt 0 ] && shift
case "$cmd $#" in
  "check 1") cmd_check "$@" ;;
  "prereqs 0") cmd_prereqs ;;
  "cache-keys 0") cmd_cache_keys ;;
  "build 1") cmd_build "$@" ;;
  "keychain-setup 0") cmd_keychain_setup ;;
  "keychain-cleanup 0") cmd_keychain_cleanup ;;
  "sign 2") cmd_sign "$@" ;;
  "appcast 3") cmd_appcast "$@" ;;
  *) sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//' >&2; exit 2 ;;
esac
