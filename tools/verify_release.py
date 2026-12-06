"""Verify the exact release asset set and stream-check every SHA-256 sidecar."""

import hashlib
from pathlib import Path
import re
import sys


def verify_release(root: Path, tag: str) -> None:
    if not re.fullmatch(r"v[0-9]+\.[0-9]+\.[0-9]+(?:-[0-9A-Za-z.-]+)?", tag):
        raise ValueError("invalid release tag")
    if not root.is_dir() or root.is_symlink():
        raise ValueError("release directory must be a regular directory")

    escaped = re.escape(tag)
    expected = [
        rf"spectra-sim-{escaped}-linux-(?:x64|arm64)\.tar\.gz",
        rf"spectra-sim-{escaped}-macos-(?:x64|arm64)\.tar\.gz",
        rf"spectra-sim-{escaped}-windows-(?:x64|arm64)\.zip",
        rf"spectra-orekit-sidecar-{re.escape(tag[1:])}\.jar",
    ]
    entries = {p.name: p for p in root.iterdir()}
    if any(p.is_symlink() or not p.is_file() for p in entries.values()):
        raise ValueError("release directory contains a non-regular file")
    assets = set(entries) - {n for n in entries if n.endswith(".sha256")}
    if len(assets) != len(expected):
        raise ValueError("unexpected number of release assets")
    for pattern in expected:
        if sum(re.fullmatch(pattern, name) is not None for name in assets) != 1:
            raise ValueError(f"missing or duplicate release asset: {pattern}")
    if set(entries) != assets | {name + ".sha256" for name in assets}:
        raise ValueError("missing or orphan checksum file")
    for name in sorted(assets):
        sidecar = entries[name + ".sha256"]
        if sidecar.stat().st_size > 1024:
            raise ValueError(f"oversized checksum: {name}")
        declared = sidecar.read_text(encoding="ascii").strip()
        match = re.fullmatch(r"([0-9a-f]{64}) [ *](.+)", declared)
        if match is None or match[2] != name:
            raise ValueError(f"invalid checksum filename or format: {name}")
        digest = hashlib.sha256()
        with entries[name].open("rb") as stream:
            for chunk in iter(lambda: stream.read(1024 * 1024), b""):
                digest.update(chunk)
        if digest.hexdigest() != match[1]:
            raise ValueError(f"checksum mismatch: {name}")
        print(f"verified {name}")


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("usage: verify_release.py DIRECTORY TAG")
    try:
        verify_release(Path(sys.argv[1]), sys.argv[2])
    except (OSError, ValueError) as error:
        sys.exit(f"release verification failed: {error}")
