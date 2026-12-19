#!/usr/bin/env python3
"""Prepares a release: bumps the crate's version and moves the CHANGELOG entries.

Usage: release_prep.py BUMP [ROOT]
       release_prep.py notes VERSION [ROOT]

BUMP is `patch`, `minor`, `major` or a version such as `0.3.0` or `v0.3.0`, each
with an optional `-rc.N`, as in `minor-rc.1`. It rewrites `Cargo.toml`, the
crate's entry in `Cargo.lock`, and `CHANGELOG.md`, where the entries under
`## Unreleased` move under `## X.Y.Z` and an empty `## Unreleased` stays above
them. A release also takes in the sections of its release candidates, one `###`
group each. It prints the new version.

`notes` prints the release notes' summary of VERSION's CHANGELOG section: each
entry's bold headline under its `###` group, and a link to the full section at
the tag, with the repository taken from `Cargo.toml`.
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


def joined(pieces: list[str]) -> str:
    """Pieces apart by a blank line, except a list after a list, which stays one list."""
    out = ""
    for piece in filter(None, pieces):
        if out:
            out += "\n" if piece.startswith("- ") and out.startswith("- ") else "\n\n"
        out += piece
    return out


def merged(bodies: list[str]) -> str:
    """Section bodies, newest first, as one: the text above any `###` heading, then
    each heading once, with the newest entries first under it."""
    intros: list[str] = []
    groups: dict[str, list[str]] = {}
    for body in bodies:
        parts = re.split(r"^(### .*)$", body, flags=re.M)
        intros.append(parts[0].strip())
        for heading, text in zip(parts[1::2], parts[2::2]):
            groups.setdefault(heading, []).append(text.strip())
    return joined([*intros, *(joined([heading, joined(texts)]) for heading, texts in groups.items())])


def one_line(text: str) -> str:
    return " ".join(line.strip() for line in text.split("\n"))


def summary(notes: str, version: str, repo: str) -> str:
    """The release page's form of `version`'s section: its text above the first
    `###`, then each group's bold headlines, or the list that opens a group,
    linked to the full section."""
    found = section(notes, version)
    if not found:
        fail(f"CHANGELOG.md has no '## {version}' heading")
    anchor = re.sub(r"[^\w -]", "", version.lower()).replace(" ", "-")
    link = f"https://github.com/{repo}/blob/v{version}/CHANGELOG.md#{anchor}"
    intro: list[str] = []
    groups: list[tuple[str, list[str]]] = [("", [])]
    opening = True
    for block in re.split(r"\n\s*\n", found.group(1).strip()):
        headline = re.match(r"\*\*(.+?)\*\*", block, re.S)
        if block.startswith("### "):
            groups.append((block.strip(), []))
            opening = True
            continue
        if headline:
            groups[-1][1].append(f"- {one_line(headline.group(1))}")
        elif opening and re.match(r"[-*+] ", block):
            groups[-1][1].extend(f"- {one_line(item.strip())}" for item in re.split(r"^[-*+] ", block, flags=re.M)[1:])
        elif block and not groups[-1][0]:
            intro.append(one_line(block))
        opening = False
    if not intro and not any(items for _, items in groups):
        return "## Changelog\n\nNo user-facing changes are listed for this version.\n"
    parts = ["## Changelog", f"Highlights. Each entry's full explanation is in [CHANGELOG.md]({link}).", *intro]
    for heading, items in groups:
        if items:
            parts += [heading, "\n".join(items)] if heading else ["\n".join(items)]
    return "\n\n".join(parts) + "\n"


def notes_main(arguments: list[str]) -> None:
    if len(arguments) not in (1, 2):
        fail("usage: release_prep.py notes VERSION [ROOT]")
    version = str(parse(arguments[0]))
    root = Path(arguments[1]) if len(arguments) == 2 else Path.cwd()
    toml = (root / "Cargo.toml").read_text()
    repo = re.search(r'^repository = "https://github\.com/([^"/]+/[^"/]+?)(?:\.git)?"$', toml, re.M)
    if not repo:
        fail("Cargo.toml has no GitHub repository")
    print(summary((root / "CHANGELOG.md").read_text(), version, repo.group(1)), end="")


def main() -> None:
    if sys.argv[1:2] == ["notes"]:
        return notes_main(sys.argv[2:])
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
    body = merged(entries)
    # A release candidate or a patch may ship nothing worth an entry.
    if not body and not new.prerelease and new.patch == 0:
        fail(
            "'## Unreleased' and the release candidates are empty, "
            "and a minor or major release needs entries"
        )
    body = body + "\n\n" if body else ""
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
