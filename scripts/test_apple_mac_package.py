"""The Mac app's Info.plist (scripts/apple-mac-package.py), without building.

  python3 -m unittest discover -s scripts -p 'test_*.py'
"""
import importlib.util
import os
import re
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


if __name__ == "__main__":
    unittest.main()
