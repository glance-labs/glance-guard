#!/usr/bin/env python3
"""Prepares a release: bumps the crate's version and moves the CHANGELOG entries.

Usage: release_prep.py BUMP [ROOT]

BUMP is `patch`, `minor`, `major` or a version such as `0.3.0` or `v0.3.0`, each
with an optional `-rc.N`, as in `minor-rc.1`. It rewrites `Cargo.toml`, the
crate's entry in `Cargo.lock`, and `CHANGELOG.md`, where the entries under
`## Unreleased` move under `## X.Y.Z` and an empty `## Unreleased` stays above
them. It prints the new version.
"""

import re
import sys
from pathlib import Path
from typing import NoReturn

CRATE = "glance-guard"
VERSION = r"v?(\d+)\.(\d+)\.(\d+)(?:-rc\.(\d+))?"


def fail(message: str) -> NoReturn:
    print(f"error: {message}", file=sys.stderr)
    sys.exit(1)


def parse(version: str) -> tuple[int, int, int, int | None]:
    found = re.fullmatch(VERSION, version)
    if not found:
        fail(f"{version!r} is not patch, minor, major or X.Y.Z, with an optional -rc.N")
    major, minor, patch, rc = found.groups()
    return int(major), int(minor), int(patch), None if rc is None else int(rc)


def text(version: tuple[int, int, int, int | None]) -> str:
    major, minor, patch, rc = version
    return f"{major}.{minor}.{patch}" + ("" if rc is None else f"-rc.{rc}")


def order(version: tuple[int, int, int, int | None]) -> tuple[int, int, int, float]:
    """A release candidate comes before its release."""
    major, minor, patch, rc = version
    return major, minor, patch, float("inf") if rc is None else rc


def bumped(current: tuple[int, int, int, int | None], bump: str) -> tuple[int, int, int, int | None]:
    keyword, has_rc, rc = bump.partition("-rc.")
    if keyword not in ("patch", "minor", "major"):
        return parse(bump)
    if has_rc and not (rc.isascii() and rc.isdecimal()):
        fail(f"{bump!r} has no number after -rc.")
    major, minor, patch, current_rc = current
    # From a candidate for the same kind of release, that release comes next.
    if current_rc is None or keyword != kind((major, minor, patch)):
        major, minor, patch = {
            "major": (major + 1, 0, 0),
            "minor": (major, minor + 1, 0),
            "patch": (major, minor, patch + 1),
        }[keyword]
    return major, minor, patch, int(rc) if rc else None


def kind(version: tuple[int, int, int]) -> str:
    """`1.0.0` is a major release, `0.3.0` a minor one, and `0.3.1` a patch."""
    _, minor, patch = version
    if patch:
        return "patch"
    return "minor" if minor else "major"


def main() -> None:
    if len(sys.argv) not in (2, 3):
        fail("usage: release_prep.py BUMP [ROOT]")
    bump = sys.argv[1]
    root = Path(sys.argv[2]) if len(sys.argv) == 3 else Path.cwd()
    manifest, lock, changelog = (root / name for name in ("Cargo.toml", "Cargo.lock", "CHANGELOG.md"))

    toml = manifest.read_text()
    found = re.search(r'^version = "([^"]+)"$', toml, re.M)
    if not found:
        fail("Cargo.toml has no version")
    current = parse(found.group(1))
    new = bumped(current, bump)
    version = text(new)
    if order(new) <= order(current):
        fail(f"{version} is not greater than {found.group(1)}")

    notes = changelog.read_text()
    if re.search(rf"^## {re.escape(version)}$", notes, re.M):
        fail(f"CHANGELOG.md already has a '## {version}' heading")
    unreleased = re.search(r"^## Unreleased\n(.*?)(?=^## |\Z)", notes, re.M | re.S)
    if not unreleased:
        fail("CHANGELOG.md has no '## Unreleased' heading")
    entries = unreleased.group(1).strip()
    # A release candidate or a patch may ship nothing worth an entry. A minor or major
    # release needs some, here or in one of its release candidates.
    if not entries and new[3] is None and kind(new[:3]) != "patch":
        candidates = rf"^## {re.escape(version)}-rc\.\d+\n(.*?)(?=^## |\Z)"
        if not any(found.strip() for found in re.findall(candidates, notes, re.M | re.S)):
            fail("'## Unreleased' is empty, and a minor or major release needs entries")
    section = f"## {version}\n\n{entries}\n\n" if entries else f"## {version}\n\n"
    notes = notes[: unreleased.start()] + "## Unreleased\n\n" + section + notes[unreleased.end() :]

    entry = re.compile(rf'(\[\[package\]\]\nname = "{re.escape(CRATE)}"\nversion = )"[^"]+"')
    locked = lock.read_text()
    if not entry.search(locked):
        fail(f"Cargo.lock has no entry for {CRATE}")

    manifest.write_text(toml[: found.start(1)] + version + toml[found.end(1) :])
    lock.write_text(entry.sub(rf'\1"{version}"', locked, count=1))
    changelog.write_text(notes.rstrip("\n") + "\n")
    print(version)


if __name__ == "__main__":
    main()
