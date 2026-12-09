"""The Mac app's Info.plist and update keys (scripts/apple-mac-package.py), without building.

  python3 -m unittest discover -s scripts -p 'test_*.py'
"""
import importlib.util
import os
import re
import tempfile
import unittest
from pathlib import Path
from unittest import mock

spec = importlib.util.spec_from_file_location("apple_mac_package", Path(__file__).with_name("apple-mac-package.py"))
pkg = importlib.util.module_from_spec(spec)
spec.loader.exec_module(pkg)


class InfoPlist(unittest.TestCase):
    def test_cfbundleversion_is_the_build_number(self):
        info = pkg.info_plist("local.yahui.mac", "0.0.8", "20261210.0130", "1a2b3c4d5e6f", {})
        self.assertEqual(info["CFBundleShortVersionString"], "0.0.8")
        self.assertEqual(info["CFBundleVersion"], "20261210.0130")
        self.assertEqual(info["YahuiCommit"], "1a2b3c4d5e6f")

    def test_the_build_number_is_given_else_the_environment_else_now(self):
        with mock.patch.dict(os.environ, {"YAHUI_BUILD_NUMBER": "20261210.0130"}):
            self.assertEqual(pkg.build_number("20261211.0000"), "20261211.0000")
            self.assertEqual(pkg.build_number(), "20261210.0130")
        with mock.patch.dict(os.environ, {"YAHUI_BUILD_NUMBER": ""}):
            self.assertRegex(pkg.build_number(), re.compile(r"^\d{8}\.\d{4}$"))
        with self.assertRaises(SystemExit):
            pkg.build_number("1")



KEY = "8sXk4x2T0b3m0bKkq5Vq0Q2hY3dH6m1Gx6r0yS9cQ0A="  # 32 bytes, made up


class UpdateKeys(unittest.TestCase):
    def test_no_key_no_update_keys(self):
        self.assertEqual(pkg.update_keys("local.yahui.mac", environ={}), {})
        self.assertEqual(pkg.update_keys("dev.yahui.mac", environ={}, key_file="/nonexistent/key"), {})
        info = pkg.info_plist("local.yahui.mac", "0.0.8", "20261210.0130", "c", {}, pkg.update_keys("local.yahui.mac", environ={}))
        self.assertNotIn("SUPublicEDKey", info)
        self.assertNotIn("SUFeedURL", info)

    def test_the_key_given_or_from_the_environment_with_the_default_feed(self):
        self.assertEqual(pkg.update_keys("local.yahui.mac", KEY, environ={}),
                         {"SUFeedURL": pkg.DEFAULT_FEED, "SUPublicEDKey": KEY})
        self.assertEqual(pkg.update_keys("local.yahui.mac", environ={"YAHUI_SPARKLE_PUBLIC_KEY": KEY,
                                                                    "YAHUI_SPARKLE_FEED_URL": "http://localhost:8000/appcast.xml"}),
                         {"SUFeedURL": "http://localhost:8000/appcast.xml", "SUPublicEDKey": KEY})
        self.assertEqual(pkg.DEFAULT_FEED, "https://github.com/zhengbuqian/yahui/releases/latest/download/appcast.xml")
        info = pkg.info_plist("dev.yahui.mac", "0.0.8", "20261210.0130", "c", {}, pkg.update_keys("dev.yahui.mac", KEY, environ={}))
        self.assertEqual(info["SUPublicEDKey"], KEY)

    def test_the_key_file_applies_to_the_release_bundle_id_only(self):
        with tempfile.TemporaryDirectory() as d:
            f = Path(d) / "sparkle-public-key"
            f.write_text("# a comment\n\n" + KEY + "\n")
            self.assertEqual(pkg.update_keys("dev.yahui.mac", environ={}, key_file=f)["SUPublicEDKey"], KEY)
            self.assertEqual(pkg.update_keys("local.yahui.mac", environ={}, key_file=f), {})
            f.write_text("# only comments\n")
            self.assertEqual(pkg.update_keys("dev.yahui.mac", environ={}, key_file=f), {})

    def test_release_builds_carry_the_repositorys_key(self):
        f = Path(__file__).resolve().parents[1] / "apple/sparkle-public-key"
        keys = pkg.update_keys("dev.yahui.mac", environ={}, key_file=f)
        self.assertEqual(keys["SUPublicEDKey"], pkg.read_key_file(f))
        self.assertEqual(keys["SUFeedURL"], pkg.DEFAULT_FEED)
        self.assertEqual(pkg.update_keys("local.yahui.mac", environ={}, key_file=f), {}, "test builds never update")

    def test_a_key_that_is_not_32_bytes_of_base64_stops_the_build(self):
        for bad in ("not base64!", "AAAA", KEY + "AAAA"):
            with self.assertRaises(SystemExit):
                pkg.update_keys("dev.yahui.mac", bad, environ={})

    def test_sparkle_is_the_only_library_outside_the_system(self):
        self.assertTrue(pkg.allowed_library("/usr/lib/libSystem.B.dylib"))
        self.assertTrue(pkg.allowed_library("@rpath/Sparkle.framework/Versions/B/Sparkle"))
        self.assertFalse(pkg.allowed_library("@rpath/Other.framework/Other"))
        self.assertFalse(pkg.allowed_library("/opt/homebrew/lib/libz.dylib"))

if __name__ == "__main__":
    unittest.main()
