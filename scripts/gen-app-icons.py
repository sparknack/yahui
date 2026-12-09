#!/usr/bin/env python3
"""The app icons, made from the designs in design/app-icons (never by hand).

  scripts/gen-app-icons.py mac RESOURCES_DIR   (macOS: needs sips and iconutil)
      RESOURCES_DIR/AppIcon.icns       the bundle's icon: 光标 y (cursor), light
      RESOURCES_DIR/AppIcons/*.png     the three designs' -mac and -mac-dark
                                       PNGs, for the Dock icon chosen in Settings
  scripts/gen-app-icons.py ios XCASSETS_DIR    (any OS: copies and writes JSON)
      XCASSETS_DIR/AppIcon.appiconset             primary: cursor (light, dark, tinted)
      XCASSETS_DIR/AppIcon-monogram.appiconset    alternate icons, each with its
      XCASSETS_DIR/AppIcon-bi.appiconset          light, dark and tinted variants
      XCASSETS_DIR/AppIconPreview-<name>.imageset the light design, drawn in the
                                                  app (Settings, sheets)

Designs: design/app-icons/yahui-<name>-{ios-light,ios-dark,ios-tinted,mac,mac-dark}.png
(1024 px; the iOS ones full-bleed, the Mac ones already shaped). See its README.txt.
Files are written over in place; nothing in the output is deleted. The Mac
iconset is drawn in the fixed scratch /tmp/yahui-gen-app-icons (removed by that
literal path).
"""
import json, os, shutil, subprocess, sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "design/app-icons")
NAMES = ["monogram", "cursor", "bi"]
PRIMARY = "cursor"


def src(name, variant):
    p = os.path.join(SRC, f"yahui-{name}-{variant}.png")
    if not os.path.isfile(p):
        sys.exit(f"missing {p}")
    return p


def mac(res):
    os.makedirs(os.path.join(res, "AppIcons"), exist_ok=True)
    for n in NAMES:
        for v in ("mac", "mac-dark"):
            shutil.copyfile(src(n, v), os.path.join(res, "AppIcons", f"yahui-{n}-{v}.png"))
    shutil.rmtree("/tmp/yahui-gen-app-icons", ignore_errors=True)
    os.makedirs("/tmp/yahui-gen-app-icons/AppIcon.iconset")
    iconset = "/tmp/yahui-gen-app-icons/AppIcon.iconset"
    base = src(PRIMARY, "mac")
    for size in (16, 32, 128, 256, 512):
        for scale in (1, 2):
            px = size * scale
            name = f"icon_{size}x{size}{'@2x' if scale == 2 else ''}.png"
            subprocess.run(["sips", "-z", str(px), str(px), base, "--out", os.path.join(iconset, name)],
                           check=True, capture_output=True)
    subprocess.run(["iconutil", "-c", "icns", iconset, "-o", os.path.join(res, "AppIcon.icns")], check=True)
    shutil.rmtree("/tmp/yahui-gen-app-icons")
    # No dark variant for the bundle: an asset catalog app icon with a dark
    # appearance compiles (actool) without its dark images for macOS (tried
    # with Xcode 26.2); the dark designs serve the Dock icon at run time.
    return False


def ios(xcassets):
    os.makedirs(xcassets, exist_ok=True)
    with open(os.path.join(xcassets, "Contents.json"), "w") as f:
        json.dump({"info": {"author": "gen-app-icons.py", "version": 1}}, f, indent=2)
    for n in NAMES:
        set_name = "AppIcon" if n == PRIMARY else f"AppIcon-{n}"
        d = os.path.join(xcassets, set_name + ".appiconset")
        os.makedirs(d, exist_ok=True)
        images = []
        for v, appearance in (("ios-light", None), ("ios-dark", "dark"), ("ios-tinted", "tinted")):
            fn = f"{n}-{v}.png"
            shutil.copyfile(src(n, v), os.path.join(d, fn))
            img = {"filename": fn, "idiom": "universal", "platform": "ios", "size": "1024x1024"}
            if appearance:
                img["appearances"] = [{"appearance": "luminosity", "value": appearance}]
            images.append(img)
        with open(os.path.join(d, "Contents.json"), "w") as f:
            json.dump({"images": images, "info": {"author": "gen-app-icons.py", "version": 1}}, f, indent=2)
        p = os.path.join(xcassets, f"AppIconPreview-{n}.imageset")
        os.makedirs(p, exist_ok=True)
        shutil.copyfile(src(n, "ios-light"), os.path.join(p, f"{n}.png"))
        with open(os.path.join(p, "Contents.json"), "w") as f:
            json.dump({"images": [{"filename": f"{n}.png", "idiom": "universal"}],
                       "info": {"author": "gen-app-icons.py", "version": 1}}, f, indent=2)


if __name__ == "__main__":
    if len(sys.argv) != 3 or sys.argv[1] not in ("mac", "ios"):
        sys.exit(__doc__)
    if sys.argv[1] == "mac":
        print("asset-catalog" if mac(os.path.abspath(sys.argv[2])) else "icns-only")
    else:
        ios(os.path.abspath(sys.argv[2]))
