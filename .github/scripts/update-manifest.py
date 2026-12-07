#!/usr/bin/env python3
"""Writes update.json: the version and the SHA-256 of each platform's binary.

Usage: update-manifest.py <dist dir> <version>

The agent downloads this file from the latest release, checks its signature
(update.json.sig, made in the release workflow) and then the hash of the binary.
"""
import hashlib
import json
import pathlib
import sys

BINARIES = {
    "windows-x86_64": "nubit-hardware-agent-windows-x86_64.exe",
    "linux-x86_64": "nubit-hardware-agent-linux-x86_64",
    "macos-x86_64": "nubit-hardware-agent-macos-x86_64",
    "macos-arm64": "nubit-hardware-agent-macos-arm64",
}


def main() -> None:
    dist = pathlib.Path(sys.argv[1])
    version = sys.argv[2].removeprefix("v")
    assets = {}
    for platform, name in BINARIES.items():
        path = dist / name
        if not path.is_file():
            sys.exit(f"missing binary: {path}")
        assets[platform] = {
            "file": name,
            "sha256": hashlib.sha256(path.read_bytes()).hexdigest(),
        }
    manifest = {"version": version, "assets": assets}
    (dist / "update.json").write_text(json.dumps(manifest, indent=2) + "\n")


if __name__ == "__main__":
    main()
