#!/usr/bin/env python3
"""Assemble YahuiMac.app from apple/Packages/YahuiApp (macOS only).

  scripts/apple-mac-package.py [--out DIR/YahuiMac.app] [--scratch-path DIR] [-c debug|release]
      [--gateway PATH] [--remote-payloads DIR] [--version V] [--commit SHA] [--build-number N]

Builds the YahuiMac product with SwiftPM (GhosttyKit.xcframework must already
be in apple/Packages/YahuiApp and YahuiFFI.xcframework in
apple/Packages/YahuiKit: apple/scripts/build-rust-apple.sh builds the latter;
copy the former from apple/build after apple/scripts/build-ghosttykit.sh),
then writes the bundle: Contents/MacOS/YahuiMac, resource bundles, Info.plist,
an ad-hoc signature (a release is signed again with Developer ID by
apple/scripts/sign-mac-app.sh). Both xcframeworks are static libraries, so they are linked into
the executable; the script checks that the binary loads no dylib from
outside the system (otool -L). The debug configuration (the default) keeps
the control socket the GUI checks use (--control).

--gateway puts the app's own hub (a macOS yahui-gateway) into
Contents/Helpers/yahui-gateway (the app starts it: BuiltInHub);
--remote-payloads copies the yahui-gateway-linux-* binaries the app uploads
to Linux machines into Contents/Resources/remote/. The relay Worker project
(relay/cloudflare, without node_modules) always goes into
Contents/Resources/relay/cloudflare. Without --gateway the app
can only be started with --invites (or --gateway=PATH). --version,
--build-number and --commit go into Info.plist (CFBundleShortVersionString,
CFBundleVersion, YahuiCommit: About Yahui shows them). The build number is
when the build was made, UTC YYYYMMDD.HHMM, the same as the gateway's
(`yahui-gateway build-info`) when both are built together: --build-number,
else YAHUI_BUILD_NUMBER, else now. Release packaging: apple/scripts/package-mac-release.sh.

Updates (Sparkle; docs/06-release/06.01 "Updates"): Sparkle.framework goes into
Contents/Frameworks (without its XPC services: the app is not sandboxed). The
app updates itself only when Info.plist carries the EdDSA public key of the
release feed (SUPublicEDKey) and the feed (SUFeedURL): the key is
--sparkle-public-key, else YAHUI_SPARKLE_PUBLIC_KEY, else, for the release
bundle id dev.yahui.mac only, the file apple/sparkle-public-key; the feed is
YAHUI_SPARKLE_FEED_URL, else the latest GitHub release's appcast.xml. Without a
key nothing is written and the build never updates (a test build, a build
from source).

The default output apple/build/YahuiMac.app is replaced (removed by that literal
path from the repository root); an --out that exists is refused, never deleted.
"""
import argparse
import base64
import os
import plistlib
import shutil
import subprocess
import re
import sys
import time
from pathlib import Path


def build_number(given=None):
    """The build number: `given`, else YAHUI_BUILD_NUMBER, else now (UTC YYYYMMDD.HHMM)."""
    n = given or os.environ.get("YAHUI_BUILD_NUMBER", "").strip() or time.strftime("%Y%m%d.%H%M", time.gmtime())
    if not re.fullmatch(r"\d{8}\.\d{4}", n):
        raise SystemExit(f"the build number must be UTC YYYYMMDD.HHMM, not {n!r}")
    return n


# The feed every release reads: the appcast of the latest GitHub release.
DEFAULT_FEED = "https://github.com/zhengbuqian/yahui/releases/latest/download/appcast.xml"
# The release bundle id: the only one the key file in the repository applies to.
RELEASE_BUNDLE_ID = "dev.yahui.mac"


def read_key_file(path):
    """The key in `path`: its first line that is neither empty nor a # comment ("" if none)."""
    try:
        lines = Path(path).read_text().splitlines()
    except FileNotFoundError:
        return ""
    return next((l.strip() for l in lines if l.strip() and not l.strip().startswith("#")), "")


def update_keys(bundle_id, given=None, environ=None, key_file=None):
    """Info.plist's update keys: SUFeedURL and SUPublicEDKey, or {} when there is no key."""
    environ = os.environ if environ is None else environ
    key = (given or environ.get("YAHUI_SPARKLE_PUBLIC_KEY", "")).strip()
    if not key and bundle_id == RELEASE_BUNDLE_ID and key_file is not None:
        key = read_key_file(key_file)
    if not key:
        return {}
    try:
        raw = base64.b64decode(key, validate=True)
    except ValueError:
        raw = b""
    if len(raw) != 32:
        raise SystemExit(f"the Sparkle public key must be a base64 Ed25519 key (32 bytes), not {key!r}")
    feed = environ.get("YAHUI_SPARKLE_FEED_URL", "").strip() or DEFAULT_FEED
    return {"SUFeedURL": feed, "SUPublicEDKey": key}


def info_plist(bundle_id, version, build, commit, icon_keys, update=None):
    """The app's Info.plist (`update`: update_keys())."""
    return {
        "CFBundleExecutable": "YahuiMac", "CFBundleIdentifier": bundle_id,
        "CFBundleName": "Yahui", "CFBundleDisplayName": "Yahui",
        "CFBundlePackageType": "APPL", "CFBundleShortVersionString": version, "CFBundleVersion": build,
        "YahuiCommit": commit, **icon_keys,
        "LSMinimumSystemVersion": "26.0", "NSHighResolutionCapable": True,
        "NSPrincipalClass": "NSApplication", "LSApplicationCategoryType": "public.app-category.developer-tools",
        **(update or {}),
    }


def allowed_library(line):
    """otool -L lines the executable may have: the system's, and the bundled Sparkle."""
    return line.startswith(("/usr/lib/", "/System/", "@rpath/Sparkle.framework/"))


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--out", type=Path)
    p.add_argument("--scratch-path", type=Path)
    p.add_argument("-c", "--configuration", default="debug", choices=["debug", "release"])
    p.add_argument("--define-debug", action="store_true",
                   help="compile with DEBUG defined (with -c release: an optimised build that keeps the test socket; checks only)")
    p.add_argument("--bundle-id", default="local.yahui.mac",
                   help="local.yahui.mac: test builds (the default); dev.yahui.mac: releases (package-mac-release.sh)")
    p.add_argument("--version", default=None, help="default: apple/VERSION")
    p.add_argument("--commit", default="unknown")
    p.add_argument("--build-number", help="UTC YYYYMMDD.HHMM; default: YAHUI_BUILD_NUMBER, else now")
    p.add_argument("--gateway", type=Path)
    p.add_argument("--remote-payloads", type=Path)
    p.add_argument("--sparkle-public-key", help="base64 EdDSA public key of the update feed (SUPublicEDKey)")
    a = p.parse_args()
    root = Path(__file__).resolve().parents[1]
    package = root / "apple/Packages/YahuiApp"
    version = a.version or (root / "apple/VERSION").read_text().strip()
    build = build_number(a.build_number)
    update = update_keys(a.bundle_id, a.sparkle_public_key, key_file=root / "apple/sparkle-public-key")
    out = (a.out or root / "apple/build/YahuiMac.app").absolute()
    if a.out and out.exists():
        raise SystemExit(f"{out} exists: remove it or choose another --out")
    swift = ["swift", "build", "--package-path", str(package), "-c", a.configuration]
    if a.scratch_path:
        swift += ["--scratch-path", str(a.scratch_path.absolute())]
    if a.define_debug:
        swift += ["-Xswiftc", "-DDEBUG"]
    t0 = time.time()
    subprocess.run(swift + ["--product", "YahuiMac"], check=True)
    t_build = time.time() - t0
    bin_dir = Path(subprocess.check_output(swift + ["--show-bin-path"], text=True).strip())

    if not a.out:
        here = os.getcwd()
        os.chdir(root)
        if not Path("apple/Packages/YahuiApp/Package.swift").is_file():
            raise SystemExit(f"not the repository root: {root}")
        shutil.rmtree("apple/build/YahuiMac.app", ignore_errors=True)
        os.chdir(here)
    contents = out / "Contents"
    (contents / "MacOS").mkdir(parents=True)
    shutil.copy2(bin_dir / "YahuiMac", contents / "MacOS/YahuiMac")
    # Sparkle (the app's update), without its XPC services (only sandboxed apps use them).
    sparkle = bin_dir / "Sparkle.framework"
    if not sparkle.is_dir():
        sys.exit(f"no Sparkle.framework in {bin_dir}")
    (contents / "Frameworks").mkdir()
    shutil.copytree(sparkle, contents / "Frameworks/Sparkle.framework", symlinks=True,
                    ignore=lambda d, names: ["XPCServices"] if "XPCServices" in names else [])
    resources = contents / "Resources"
    resources.mkdir()
    for bundle in bin_dir.glob("*.bundle"):
        shutil.copytree(bundle, resources / bundle.name)
    if a.gateway:
        (contents / "Helpers").mkdir()
        shutil.copy2(a.gateway, contents / "Helpers/yahui-gateway")
        (contents / "Helpers/yahui-gateway").chmod(0o755)
    if a.remote_payloads:
        remote = resources / "remote"
        remote.mkdir()
        payloads = sorted(a.remote_payloads.glob("yahui-gateway-linux-*"))
        if not payloads:
            sys.exit(f"no yahui-gateway-linux-* in {a.remote_payloads}")
        for f in payloads:
            shutil.copy2(f, remote / f.name)
            (remote / f.name).chmod(0o755)
    # The relay Worker project (docs/02-gateway/02.08): the gateway copies it
    # to the user's relay folder and the Remote Access page's commands run
    # there. Source, package.json, lockfile, config; no node_modules.
    relay = resources / "relay/cloudflare"
    for name in ("package.json", "package-lock.json", "cloudflare.config.ts", "src/index.js", "src/auth.js"):
        (relay / name).parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(root / "relay/cloudflare" / name, relay / name)
    # The app icons (scripts/gen-app-icons.py, from design/app-icons): the
    # bundle's icon (Cursor) and the three designs for the Dock icon chosen
    # in Settings.
    icons = subprocess.run([sys.executable, str(root / "scripts/gen-app-icons.py"), "mac", str(resources)],
                           check=True, capture_output=True, text=True).stdout.strip()
    icon_keys = {"CFBundleIconFile": "AppIcon"}
    if icons.endswith("asset-catalog"):
        # The asset catalog's icon, with the dark design (Assets.car).
        icon_keys["CFBundleIconName"] = "AppIcon"
    with (contents / "Info.plist").open("wb") as f:
        plistlib.dump(info_plist(a.bundle_id, version, build, a.commit, icon_keys, update), f)
    # Ad-hoc signatures (no developer account), inside out: Sparkle's helpers and the framework
    # (its own signature no longer covers it without the XPC services), the gateway, the app.
    framework = contents / "Frameworks/Sparkle.framework"
    for part in ("Versions/B/Autoupdate", "Versions/B/Updater.app", ""):
        subprocess.run(["codesign", "--force", "--sign", "-", str(framework / part)], check=True)
    if a.gateway:
        subprocess.run(["codesign", "--force", "--sign", "-", str(contents / "Helpers/yahui-gateway")], check=True)
    subprocess.run(["codesign", "--force", "--sign", "-", str(out)], check=True)

    libs = subprocess.check_output(["otool", "-L", str(contents / "MacOS/YahuiMac")], text=True).splitlines()[1:]
    foreign = [l.strip() for l in libs if not allowed_library(l.strip())]
    if foreign:
        print("unexpected dylibs:", *foreign, sep="\n  ", file=sys.stderr)
        sys.exit(1)
    size = (contents / "MacOS/YahuiMac").stat().st_size
    print(f"{out}  {version} ({build})  ({size / 1e6:.1f} MB executable, {len(libs)} libraries, build {t_build:.0f} s)"
          f"  updates {'on: ' + update['SUFeedURL'] if update else 'off (no key)'}")


if __name__ == "__main__":
    main()
