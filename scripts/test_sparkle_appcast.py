"""The Sparkle feed of a release (scripts/sparkle-appcast.py), without network or keys.

  python3 -m unittest discover -s scripts -p 'test_*.py'
"""
import importlib.util
import unittest
import xml.etree.ElementTree as ET
from pathlib import Path

spec = importlib.util.spec_from_file_location("sparkle_appcast", Path(__file__).with_name("sparkle-appcast.py"))
ac = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ac)

S = "{http://www.andymatuschak.org/xml-namespaces/sparkle}"
NOTES = """## Yahui 0.0.9 for Mac

**Download:** `Yahui-0.0.9.dmg`

### Install

1. Open the image.

### Changes in 0.0.9

- Updates arrive in the app.
- Fixed a thing.

#### Detail

More.

### Known limits

- Apple silicon only.
"""


def args(version="0.0.9", build="20261212.0130"):
    return ac.parse([
        "--repo", "example/yahui", "--version", version, "--build", build, "--minimum-system", "26.0",
        "--notes", "unused", "--file", f"Yahui-{version}.dmg", "--length", "123456",
        "--signature", "c2lnbmF0dXJl", "--pub-date", "Sat, 12 Dec 2026 01:30:00 +0000",
    ])


def items(xml):
    return ET.fromstring(xml).find("channel").findall("item")


class Appcast(unittest.TestCase):
    def test_the_new_item_carries_what_sparkle_checks(self):
        (it,) = items(ac.appcast(args(), NOTES))
        self.assertEqual(it.findtext(f"{S}version"), "20261212.0130")
        self.assertEqual(it.findtext(f"{S}shortVersionString"), "0.0.9")
        self.assertEqual(it.findtext(f"{S}minimumSystemVersion"), "26.0")
        self.assertEqual(it.findtext("link"), "https://github.com/example/yahui/releases/tag/v0.0.9")
        enc = it.find("enclosure")
        self.assertEqual(enc.get("url"), "https://github.com/example/yahui/releases/download/v0.0.9/Yahui-0.0.9.dmg")
        self.assertEqual(enc.get("length"), "123456")
        self.assertEqual(enc.get(f"{S}edSignature"), "c2lnbmF0dXJl")
        self.assertEqual(enc.get("type"), "application/octet-stream")

    def test_the_description_is_the_changes_section_as_plain_text(self):
        (it,) = items(ac.appcast(args(), NOTES))
        d = it.find("description")
        self.assertEqual(d.get(f"{S}format"), "plain-text")
        self.assertEqual(d.text, "- Updates arrive in the app.\n- Fixed a thing.\n\n#### Detail\n\nMore.\n")

    def test_notes_without_a_changes_section_are_used_whole(self):
        self.assertEqual(ac.changes("- One fix.\n\n"), "- One fix.\n")

    def test_previous_items_follow_and_the_same_version_is_replaced(self):
        old = ac.appcast(args("0.0.8", "20261210.0900"), NOTES)
        old = ac.appcast(args("0.0.9", "20261211.0900"), NOTES, old)  # an earlier 0.0.9, replaced below
        new = ac.appcast(args("0.0.9", "20261212.0130"), NOTES, old)
        self.assertEqual([i.findtext(f"{S}version") for i in items(new)], ["20261212.0130", "20261210.0900"])

    def test_at_most_keep_items(self):
        xml = None
        for n in range(ac.KEEP + 3):
            xml = ac.appcast(args(f"0.1.{n}", f"202612{10 + n:02d}.0000"), NOTES, xml)
        got = [i.findtext(f"{S}shortVersionString") for i in items(xml)]
        self.assertEqual(len(got), ac.KEEP)
        self.assertEqual(got[0], f"0.1.{ac.KEEP + 2}")

    def test_comments_of_a_signed_previous_feed_are_dropped(self):
        old = ac.appcast(args("0.0.8", "20261210.0900"), NOTES).replace("</rss>", "<!-- sparkle-signatures:\nedSignature: x\n-->\n</rss>")
        self.assertNotIn("sparkle-signatures", ac.appcast(args(), NOTES, old))

    def test_a_build_number_that_is_not_the_build_time_is_refused(self):
        with self.assertRaises(SystemExit):
            args(build="1")


if __name__ == "__main__":
    unittest.main()
