"""The Sparkle key check (scripts/sparkle-key-check.py) against RFC 8032's test vectors.

  python3 -m unittest discover -s scripts -p 'test_*.py'
"""
import base64
import importlib.util
import io
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path

spec = importlib.util.spec_from_file_location("sparkle_key_check", Path(__file__).with_name("sparkle-key-check.py"))
kc = importlib.util.module_from_spec(spec)
spec.loader.exec_module(kc)

# RFC 8032, section 7.1, TEST 1 and TEST 2: secret key (the seed) and public key.
VECTORS = [
    ("9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60",
     "d75a980182b10ab7d54bfed3c964073a0ee172f3daa62325af021a68f707511a"),
    ("4ccd089b28ff96da9db6c346ec114e0f5b8a319f35aba624da8cf6ed4fb8a6fb",
     "3d4017c3e843895a92b70aa74d1b7ebc9c982ccf2ec4968cc0cd55f12af4660c"),
]


def b64(hexstr):
    return base64.b64encode(bytes.fromhex(hexstr)).decode()


def run(public, private):
    with redirect_stdout(io.StringIO()), redirect_stderr(io.StringIO()):
        return kc.main([public], io.StringIO(private))


class KeyCheck(unittest.TestCase):
    def test_the_public_key_of_a_seed(self):
        for seed, public in VECTORS:
            self.assertEqual(kc.public_key(bytes.fromhex(seed)).hex(), public)

    def test_a_matching_pair_passes(self):
        self.assertEqual(run(b64(VECTORS[0][1]), b64(VECTORS[0][0]) + "\n"), 0)

    def test_another_pairs_public_key_fails(self):
        self.assertEqual(run(b64(VECTORS[1][1]), b64(VECTORS[0][0])), 1)

    def test_malformed_keys_are_refused(self):
        self.assertEqual(run(b64(VECTORS[0][1]), "not base64!"), 2)
        self.assertEqual(run(b64(VECTORS[0][1]), b64(VECTORS[0][0] * 2)), 2)
        self.assertEqual(run("", b64(VECTORS[0][0])), 2)


if __name__ == "__main__":
    unittest.main()
