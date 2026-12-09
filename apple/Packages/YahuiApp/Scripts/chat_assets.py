#!/usr/bin/env python3
"""Generates the chat web view's tokens.css (Sources/ChatHost/Resources/Chat):
every web token from Sources/DesignSystem/tokens.json (the DesignSystem is the
one source of colours, type, sizes and motion).

design.css in the same folder is a committed file: the design's renderer rules
for the chat pages, recoloured with these tokens. It is not generated here.

  python3 apple/Packages/YahuiApp/Scripts/chat_assets.py [--check]
"""
import os, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))
APP = os.path.dirname(HERE)
OUT = os.path.join(APP, "Sources", "ChatHost", "Resources", "Chat")
TOKENS = os.path.join(APP, "Sources", "DesignSystem", "tokens.json")


def main():
    check = "--check" in sys.argv
    os.makedirs(OUT, exist_ok=True)
    # Read from the generator's stdout: no temporary file to remove.
    tokens = subprocess.run(["node", os.path.join(HERE, "chat_tokens.mjs"), TOKENS], check=True,
                            capture_output=True, text=True, encoding="utf-8").stdout
    path = os.path.join(OUT, "tokens.css")
    old = open(path, encoding="utf-8").read() if os.path.exists(path) else None
    if old != tokens:
        if check:
            sys.exit("stale: tokens.css (run chat_assets.py)")
        open(path, "w", encoding="utf-8").write(tokens)
    print(f"{'checked' if check else 'wrote'} {path}")


if __name__ == "__main__":
    main()
