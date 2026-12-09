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

The default output apple/build/YahuiMac.app is replaced (removed by that literal
path from the repository root); an --out that exists is refused, never deleted.
"""
import argparse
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


def info_plist(bundle_id, version, build, commit, icon_keys):
    """The app's Info.plist."""
    return {
        "CFBundleExecutable": "YahuiMac", "CFBundleIdentifier": bundle_id,
        "CFBundleName": "Yahui", "CFBundleDisplayName": "Yahui",
        "CFBundlePackageType": "APPL", "CFBundleShortVersionString": version, "CFBundleVersion": build,
        "YahuiCommit": commit, **icon_keys,
        "LSMinimumSystemVersion": "26.0", "NSHighResolutionCapable": True,
        "NSPrincipalClass": "NSApplication", "LSApplicationCategoryType": "public.app-category.developer-tools",
    }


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
    a = p.parse_args()
    root = Path(__file__).resolve().parents[1]
    package = root / "apple/Packages/YahuiApp"
    version = a.version or (root / "apple/VERSION").read_text().strip()
    build = build_number(a.build_number)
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
        plistlib.dump(info_plist(a.bundle_id, version, build, a.commit, icon_keys), f)
    # Ad-hoc signatures (no developer account): the helper first, then the app.
    if a.gateway:
        subprocess.run(["codesign", "--force", "--sign", "-", str(contents / "Helpers/yahui-gateway")], check=True)
    subprocess.run(["codesign", "--force", "--sign", "-", str(out)], check=True)

    libs = subprocess.check_output(["otool", "-L", str(contents / "MacOS/YahuiMac")], text=True).splitlines()[1:]
    foreign = [l.strip() for l in libs if not l.strip().startswith(("/usr/lib/", "/System/"))]
    if foreign:
        print("unexpected dylibs:", *foreign, sep="\n  ", file=sys.stderr)
        sys.exit(1)
    size = (contents / "MacOS/YahuiMac").stat().st_size
    print(f"{out}  {version} ({build})  ({size / 1e6:.1f} MB executable, {len(libs)} system libraries, build {t_build:.0f} s)")


if __name__ == "__main__":
    main()
