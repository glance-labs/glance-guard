#!/usr/bin/env python3
"""Prepares a release: bumps the crate's version and moves the CHANGELOG entries.

Usage: release_prep.py BUMP [ROOT]

BUMP is `patch`, `minor`, `major` or a version such as `0.3.0` or `v0.3.0`, each
with an optional `-rc.N`, as in `minor-rc.1`. It rewrites `Cargo.toml`, the
crate's entry in `Cargo.lock`, and `CHANGELOG.md`, where the entries under
`## Unreleased` move under `## X.Y.Z` and an empty `## Unreleased` stays above
them. A release also takes in the sections of its release candidates. It prints
the new version.
"""

import re
import sys
from pathlib import Path
from typing import NoReturn

from semver import Version

CRATE = "glance-guard"


def fail(message: str) -> NoReturn:
    print(f"error: {message}", file=sys.stderr)
    sys.exit(1)


def parse(text: str, typed: str | None = None) -> Version:
    """A version, with `rc.N` as its only pre-release form. `typed` is what the
    error quotes, when that is not `text`."""
    quoted = repr(typed or text)
    try:
        version = Version.parse(text.removeprefix("v"))
    except ValueError:
        fail(f"{quoted} is not patch, minor, major or X.Y.Z, with an optional -rc.N")
    if version.build or (version.prerelease and not re.fullmatch(r"rc\.\d+", version.prerelease)):
        fail(f"{quoted} has a pre-release other than -rc.N")
    return version


def bumped(current: Version, bump: str) -> Version:
    keyword, has_rc, rc = bump.partition("-rc.")
    if keyword not in ("patch", "minor", "major"):
        return parse(bump)
    # From a release candidate, any keyword finishes that release.
    release = current.finalize_version() if current.prerelease else current.next_version(keyword)
    return parse(f"{release}-rc.{rc}", bump) if has_rc else release


def section(notes: str, heading: str) -> re.Match[str] | None:
    return re.search(rf"^## {re.escape(heading)}\n(.*?)(?=^## |\Z)", notes, re.M | re.S)


def main() -> None:
    if len(sys.argv) not in (2, 3):
        fail("usage: release_prep.py BUMP [ROOT]")
    bump = sys.argv[1]
    root = Path(sys.argv[2]) if len(sys.argv) == 3 else Path.cwd()
    manifest, lock, changelog = (root / name for name in ("Cargo.toml", "Cargo.lock", "CHANGELOG.md"))

    toml = manifest.read_text()
    line = re.search(r'^version = "([^"]+)"$', toml, re.M)
    if not line:
        fail("Cargo.toml has no version")
    current = parse(line.group(1))
    new = bumped(current, bump)
    if new <= current:
        fail(f"{new} is not greater than {current}")

    notes = changelog.read_text()
    if re.search(rf"^## {re.escape(str(new))}$", notes, re.M):
        fail(f"CHANGELOG.md already has a '## {new}' heading")
    unreleased = section(notes, "Unreleased")
    if not unreleased:
        fail("CHANGELOG.md has no '## Unreleased' heading")
    entries = [unreleased.group(1).strip()]
    rest = notes[: unreleased.start()] + "## Unreleased\n\n" + notes[unreleased.end() :]
    # A release takes in the sections of its own release candidates, newest first.
    if not new.prerelease:
        candidates = re.compile(rf"^## {re.escape(str(new))}-rc\.(\d+)\n(.*?)(?=^## |\Z)", re.M | re.S)
        taken = sorted(candidates.findall(rest), key=lambda one: -int(one[0]))
        entries += [body.strip() for _, body in taken]
        rest = candidates.sub("", rest)
    entries = [entry for entry in entries if entry]
    # A release candidate or a patch may ship nothing worth an entry.
    if not entries and not new.prerelease and new.patch == 0:
        fail(
            "'## Unreleased' and the release candidates are empty, "
            "and a minor or major release needs entries"
        )
    # One list, as the CHANGELOG writes it.
    body = "\n".join(entries) + "\n\n" if entries else ""
    notes = rest.replace("## Unreleased\n\n", f"## Unreleased\n\n## {new}\n\n{body}", 1)

    entry = re.compile(rf'(\[\[package\]\]\nname = "{re.escape(CRATE)}"\nversion = )"[^"]+"')
    locked = lock.read_text()
    if not entry.search(locked):
        fail(f"Cargo.lock has no entry for {CRATE}")

    manifest.write_text(toml[: line.start(1)] + str(new) + toml[line.end(1) :])
    lock.write_text(entry.sub(rf'\1"{new}"', locked, count=1))
    changelog.write_text(notes.rstrip("\n") + "\n")
    print(new)


if __name__ == "__main__":
    main()
