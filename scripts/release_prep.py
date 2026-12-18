#!/usr/bin/env python3
"""Prepares a release: bumps the crate's version and moves the CHANGELOG entries.

Usage: release_prep.py BUMP [ROOT]

BUMP is `patch`, `minor`, `major` or a version such as `0.3.0` or `v0.3.0`. It
rewrites `Cargo.toml`, the crate's entry in `Cargo.lock`, and `CHANGELOG.md`,
where the entries under `## Unreleased` move under `## X.Y.Z` and an empty
`## Unreleased` stays above them. The last line printed is the new version.
"""

import re
import sys
from pathlib import Path

CRATE = "glance-guard"


def fail(message: str) -> None:
    print(f"error: {message}", file=sys.stderr)
    sys.exit(1)


def parse(version: str) -> tuple[int, int, int]:
    found = re.fullmatch(r"v?(\d+)\.(\d+)\.(\d+)", version)
    if not found:
        fail(f"{version!r} is not patch, minor, major or X.Y.Z")
    major, minor, patch = (int(part) for part in found.groups())
    return major, minor, patch


def bumped(current: tuple[int, int, int], bump: str) -> tuple[int, int, int]:
    major, minor, patch = current
    if bump == "major":
        return major + 1, 0, 0
    if bump == "minor":
        return major, minor + 1, 0
    if bump == "patch":
        return major, minor, patch + 1
    return parse(bump)


def main() -> None:
    if len(sys.argv) not in (2, 3):
        fail("usage: release_prep.py BUMP [ROOT]")
    bump = sys.argv[1]
    root = Path(sys.argv[2]) if len(sys.argv) == 3 else Path.cwd()
    manifest, lock, changelog = (root / name for name in ("Cargo.toml", "Cargo.lock", "CHANGELOG.md"))

    text = manifest.read_text()
    found = re.search(r'^version = "([^"]+)"$', text, re.M)
    if not found:
        fail("Cargo.toml has no version")
    current = parse(found.group(1))
    new = bumped(current, bump)
    if new <= current:
        fail(f"{'.'.join(map(str, new))} is not greater than {found.group(1)}")
    version = ".".join(map(str, new))

    notes = changelog.read_text()
    if f"\n## {version}\n" in notes:
        fail(f"CHANGELOG.md already has a '## {version}' heading")
    unreleased = re.search(r"^## Unreleased\n(.*?)(?=^## |\Z)", notes, re.M | re.S)
    if not unreleased:
        fail("CHANGELOG.md has no '## Unreleased' heading")
    if not unreleased.group(1).strip() and bump in ("minor", "major"):
        fail("'## Unreleased' is empty, and a minor or major release needs entries")
    start = unreleased.start()
    notes = notes[:start] + f"## Unreleased\n\n## {version}\n" + notes[start + len("## Unreleased\n"):]

    entry = re.compile(rf'(\[\[package\]\]\nname = "{re.escape(CRATE)}"\nversion = )"[^"]+"')
    locked = lock.read_text()
    if not entry.search(locked):
        fail(f"Cargo.lock has no entry for {CRATE}")

    manifest.write_text(text[: found.start(1)] + version + text[found.end(1) :])
    lock.write_text(entry.sub(rf'\1"{version}"', locked, count=1))
    changelog.write_text(notes)
    print(version)


if __name__ == "__main__":
    main()
