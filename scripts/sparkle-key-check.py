#!/usr/bin/env python3
"""Checks that a Sparkle EdDSA private key belongs to a public key, so a release is never signed
with a key the installed apps do not accept.

  printf '%s' "$SPARKLE_ED_PRIVATE_KEY" | scripts/sparkle-key-check.py PUBLIC_KEY

The private key on standard input is the content of the file Sparkle's `generate_keys -x` writes:
base64 of the 32-byte Ed25519 seed. PUBLIC_KEY is base64 of the 32-byte public key (SUPublicEDKey).
Exit 0 when they match, 1 when not, 2 when either is malformed. Prints neither key.
The public key is derived as in RFC 8032 (section 5.1.5), with the standard library only.
"""
import base64
import binascii
import hashlib
import sys

P = 2**255 - 19
D = -121665 * pow(121666, P - 2, P) % P


def _add(a, b):
    """Point addition in extended coordinates (RFC 8032, 5.1.4)."""
    x1, y1, z1, t1 = a
    x2, y2, z2, t2 = b
    pa = (y1 - x1) * (y2 - x2) % P
    pb = (y1 + x1) * (y2 + x2) % P
    pc = 2 * t1 * t2 * D % P
    pd = 2 * z1 * z2 % P
    e, f, g, h = pb - pa, pd - pc, pd + pc, pb + pa
    return (e * f % P, g * h % P, f * g % P, e * h % P)


def _base():
    y = 4 * pow(5, P - 2, P) % P
    x2 = (y * y - 1) * pow(D * y * y + 1, P - 2, P) % P
    x = pow(x2, (P + 3) // 8, P)
    if (x * x - x2) % P:
        x = x * pow(2, (P - 1) // 4, P) % P
    if x & 1:
        x = P - x
    return (x, y, 1, x * y % P)


def public_key(seed):
    """The Ed25519 public key (32 bytes) of a 32-byte seed."""
    if len(seed) != 32:
        raise ValueError("the seed is not 32 bytes")
    h = hashlib.sha512(seed).digest()
    s = int.from_bytes(h[:32], "little")
    s &= (1 << 254) - 8
    s |= 1 << 254
    q, g = (0, 1, 1, 0), _base()
    while s:
        if s & 1:
            q = _add(q, g)
        g = _add(g, g)
        s >>= 1
    zi = pow(q[2], P - 2, P)
    x, y = q[0] * zi % P, q[1] * zi % P
    return (y | (x & 1) << 255).to_bytes(32, "little")


def decode(text, what):
    try:
        raw = base64.b64decode(text.strip(), validate=True)
    except binascii.Error:
        raw = b""
    if len(raw) != 32:
        raise ValueError(f"the {what} is not base64 of 32 bytes")
    return raw


def main(argv, stdin):
    if len(argv) != 1:
        print(__doc__.split("\n\n")[1], file=sys.stderr)
        return 2
    try:
        seed = decode(stdin.read(), "private key")
        public = decode(argv[0], "public key")
    except ValueError as e:
        print(f"sparkle-key-check: {e}", file=sys.stderr)
        return 2
    if public_key(seed) != public:
        print("sparkle-key-check: the private key does not belong to the public key", file=sys.stderr)
        return 1
    print("the Sparkle private key belongs to the public key")
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:], sys.stdin))
