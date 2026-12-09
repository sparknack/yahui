#!/usr/bin/env python3
"""Writes the Mac app's Sparkle feed (appcast.xml) to standard output: the new release's item first,
then the items of the previous feed (at most KEEP in all; an item of the same version is replaced).

  scripts/sparkle-appcast.py [--previous appcast.xml] --repo OWNER/NAME --version V --build N
      --minimum-system M --notes release-notes/vV.md --file Yahui-V.dmg --length BYTES
      --signature EDDSA --pub-date RFC822

The download is https://github.com/OWNER/NAME/releases/download/vV/FILE, a GitHub release asset.
sparkle:version is the build number (CFBundleVersion, UTC YYYYMMDD.HHMM), which Sparkle compares;
sparkle:shortVersionString is V. The description is the notes' "Changes" section (from a heading
that starts with "Changes" to the next heading of the same or a higher level), else the whole
notes, as plain text (sparkle:format="plain-text": the Markdown source, which reads as it is). apple/scripts/release-mac.sh appcast calls it and signs the feed afterwards.
"""
import argparse
import re
import sys
import xml.etree.ElementTree as ET

SPARKLE = "http://www.andymatuschak.org/xml-namespaces/sparkle"
KEEP = 10
ET.register_namespace("sparkle", SPARKLE)


def s(name):
    return f"{{{SPARKLE}}}{name}"


def changes(notes):
    """The "Changes…" section of Markdown release notes without its heading, else all of them."""
    lines = notes.splitlines()
    for i, line in enumerate(lines):
        m = re.match(r"^(#{1,6})\s+Changes\b", line)
        if not m:
            continue
        level = len(m.group(1))
        body = []
        for rest in lines[i + 1:]:
            h = re.match(r"^(#{1,6})\s", rest)
            if h and len(h.group(1)) <= level:
                break
            body.append(rest)
        return "\n".join(body).strip() + "\n"
    return notes.strip() + "\n"


def item(a, notes):
    tag = f"v{a.version}"
    it = ET.Element("item")
    ET.SubElement(it, "title").text = f"Yahui {a.version}"
    ET.SubElement(it, "pubDate").text = a.pub_date
    ET.SubElement(it, "link").text = f"https://github.com/{a.repo}/releases/tag/{tag}"
    ET.SubElement(it, s("version")).text = a.build
    ET.SubElement(it, s("shortVersionString")).text = a.version
    ET.SubElement(it, s("minimumSystemVersion")).text = a.minimum_system
    ET.SubElement(it, "description", {s("format"): "plain-text"}).text = changes(notes)
    ET.SubElement(it, "enclosure", {
        "url": f"https://github.com/{a.repo}/releases/download/{tag}/{a.file}",
        "length": str(a.length),
        "type": "application/octet-stream",
        s("edSignature"): a.signature,
    })
    return it


def appcast(a, notes, previous=None):
    rss = ET.Element("rss", {"version": "2.0"})
    channel = ET.SubElement(rss, "channel")
    ET.SubElement(channel, "title").text = "Yahui"
    ET.SubElement(channel, "link").text = f"https://github.com/{a.repo}/releases"
    channel.append(item(a, notes))
    if previous is not None:
        for old in ET.fromstring(previous).iter("item"):
            if len(channel.findall("item")) >= KEEP:
                break
            if old.findtext(s("shortVersionString")) == a.version or old.findtext(s("version")) == a.build:
                continue
            channel.append(old)
    ET.indent(rss, space="  ")
    return '<?xml version="1.0" encoding="utf-8"?>\n' + ET.tostring(rss, encoding="unicode") + "\n"


def parse(argv):
    p = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    p.add_argument("--previous")
    for name in ("repo", "version", "build", "minimum-system", "notes", "file", "signature", "pub-date"):
        p.add_argument(f"--{name}", required=True)
    p.add_argument("--length", type=int, required=True)
    a = p.parse_args(argv)
    if not re.fullmatch(r"\d+\.\d+\.\d+", a.version):
        p.error(f"--version {a.version!r} is not X.Y.Z")
    if not re.fullmatch(r"\d{8}\.\d{4}", a.build):
        p.error(f"--build {a.build!r} is not UTC YYYYMMDD.HHMM")
    return a


def main(argv):
    a = parse(argv)
    with open(a.notes, encoding="utf-8") as f:
        notes = f.read()
    previous = None
    if a.previous:
        with open(a.previous, encoding="utf-8") as f:
            previous = f.read()
    sys.stdout.write(appcast(a, notes, previous))


if __name__ == "__main__":
    main(sys.argv[1:])
