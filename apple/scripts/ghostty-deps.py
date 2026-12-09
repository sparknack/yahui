#!/usr/bin/env python3
"""Puts Ghostty's zig package dependencies into <src>/zig-pkg/<hash>/ with
curl and tar, so `zig build` needs no network of its own.

  ghostty-deps.py SRC_DIR

zig 0.17.1's own fetch fails on some build machines (TlsInitializationFailed:
it cannot load the system's root certificates there) and behind HTTP
proxies. Each `.url`/`.hash` pair of build.zig.zon and pkg/*/build.zig.zon
is downloaded (cached in ~/.cache/yahui-ghostty-deps), unpacked, and its single
top-level directory stripped (as zig does). Dependencies that fail to
download or unpack are reported and skipped: most are lazy and only some
targets need them; zig names any that are missing. Each archive is unpacked
in the fixed scratch /tmp/yahui-ghostty-deps-unpack (removed by that literal
path) and copied into zig-pkg/.
"""
import os, re, shutil, subprocess, sys

src = os.path.abspath(sys.argv[1])
cache = os.path.expanduser("~/.cache/yahui-ghostty-deps")
dest = os.path.join(src, "zig-pkg")
os.makedirs(cache, exist_ok=True)
os.makedirs(dest, exist_ok=True)

zons = [os.path.join(src, "build.zig.zon")]
pkg = os.path.join(src, "pkg")
zons += sorted(os.path.join(pkg, d, "build.zig.zon") for d in os.listdir(pkg)
               if os.path.exists(os.path.join(pkg, d, "build.zig.zon")))
pairs = {}
for z in zons:
    text = open(z).read()
    for url, h in re.findall(r'\.url\s*=\s*"([^"]+)",\s*\.hash\s*=\s*"([^"]+)"', text):
        pairs[h] = url

ok = skipped = 0
for h, url in sorted(pairs.items()):
    out = os.path.join(dest, h)
    if os.path.isdir(out):
        ok += 1
        continue
    name = os.path.basename(url.split("?")[0].split("#")[0])
    f = os.path.join(cache, name)
    if not os.path.exists(f):
        r = subprocess.run(["curl", "-sSfL", "--retry", "3", "-o", f + ".part", url])
        if r.returncode != 0:
            print(f"skip (download): {url}", file=sys.stderr)
            skipped += 1
            continue
        os.rename(f + ".part", f)
    shutil.rmtree("/tmp/yahui-ghostty-deps-unpack", ignore_errors=True)
    os.makedirs("/tmp/yahui-ghostty-deps-unpack")
    r = subprocess.run(["tar", "-xf", f, "-C", "/tmp/yahui-ghostty-deps-unpack"], capture_output=True, text=True)
    if r.returncode != 0:
        print(f"skip (unpack): {url}: {r.stderr.strip()[:200]}", file=sys.stderr)
        skipped += 1
        continue
    root = "/tmp/yahui-ghostty-deps-unpack"
    entries = os.listdir(root)
    if len(entries) == 1 and os.path.isdir(os.path.join(root, entries[0])):
        root = os.path.join(root, entries[0])
    shutil.copytree(root, out, symlinks=True)
    ok += 1
shutil.rmtree("/tmp/yahui-ghostty-deps-unpack", ignore_errors=True)
print(f"zig-pkg: {ok} dependencies ready, {skipped} skipped", file=sys.stderr)
