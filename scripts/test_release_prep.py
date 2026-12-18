#!/usr/bin/env python3
"""Runs scripts/release_prep.py on a copy of a small project and checks each file."""

import subprocess
import sys
import tempfile
from pathlib import Path

SCRIPT = Path(__file__).with_name("release_prep.py")
MANIFEST = '[package]\nname = "glance-guard"\nversion = "{v}"\n\n[dependencies]\nregex = {{ version = "1" }}\n'
LOCK = '[[package]]\nname = "glance-guard"\nversion = "{v}"\n\n[[package]]\nname = "glance-guard-x"\nversion = "1.0.0"\n'
CHANGELOG = "# Changelog\n\n## Unreleased\n\n- A change.\n\n## 0.2.1\n\n- Older.\n"
EMPTY = "# Changelog\n\n## Unreleased\n\n## 0.2.1\n\n- Older.\n"

failed = False


def check(what: str, got: object, want: object) -> None:
    global failed
    if got != want:
        print(f"{what}: want {want!r}, got {got!r}", file=sys.stderr)
        failed = True


def run(bump: str, changelog: str = CHANGELOG, current: str = "0.2.1") -> tuple[int, str, dict[str, str]]:
    """The exit status, the version printed, and each file after the run."""
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        (root / "Cargo.toml").write_text(MANIFEST.format(v=current))
        (root / "Cargo.lock").write_text(LOCK.format(v=current))
        (root / "CHANGELOG.md").write_text(changelog)
        done = subprocess.run([sys.executable, SCRIPT, bump, root], capture_output=True, text=True)
        files = {name: (root / name).read_text() for name in ("Cargo.toml", "Cargo.lock", "CHANGELOG.md")}
        return done.returncode, done.stdout.strip(), files


# Each bump, and what it moves.
for bump, want in [
    ("patch", "0.2.2"),
    ("minor", "0.3.0"),
    ("major", "1.0.0"),
    ("v0.3.0", "0.3.0"),
    ("minor-rc.1", "0.3.0-rc.1"),
]:
    status, version, files = run(bump)
    check(f"{bump} exit", status, 0)
    check(f"{bump} version", version, want)
    check(f"{bump} Cargo.toml", files["Cargo.toml"], MANIFEST.format(v=want))
    check(f"{bump} Cargo.lock", files["Cargo.lock"], LOCK.format(v=want))
    check(
        f"{bump} CHANGELOG.md",
        files["CHANGELOG.md"],
        f"# Changelog\n\n## Unreleased\n\n## {want}\n\n- A change.\n\n## 0.2.1\n\n- Older.\n",
    )

# From a release candidate, a keyword gives its release, and an explicit version works too.
for bump in ("minor", "0.3.0"):
    status, version, _ = run(bump, current="0.3.0-rc.1")
    check(f"{bump} after an rc", (status, version), (0, "0.3.0"))
status, version, _ = run("minor-rc.2", current="0.3.0-rc.1")
check("the next rc", (status, version), (0, "0.3.0-rc.2"))

# A patch or a release candidate may ship no entries, and gets an empty section.
for bump, want in [("patch", "0.2.2"), ("0.3.0-rc.1", "0.3.0-rc.1")]:
    for changelog in (EMPTY, "# Changelog\n\n## Unreleased\n\n\n\n## 0.2.1\n\n- Older.\n"):
        status, version, files = run(bump, changelog)
        check(f"empty {bump}", (status, version), (0, want))
        check(
            f"empty {bump} CHANGELOG.md",
            files["CHANGELOG.md"],
            f"# Changelog\n\n## Unreleased\n\n## {want}\n\n## 0.2.1\n\n- Older.\n",
        )

# Refused, with every file left as it was.
for bump, changelog, why in [
    ("0.2.1", CHANGELOG, "not greater"),
    ("0.1.0", CHANGELOG, "lower"),
    ("0.2.1-rc.1", CHANGELOG, "an rc of a version already out"),
    ("next", CHANGELOG, "not a version"),
    ("minor-rc.x", CHANGELOG, "no rc number"),
    ("minor", EMPTY, "a minor release with no entries"),
    ("0.3.0", EMPTY, "an explicit minor release with no entries"),
    ("1.0.0", EMPTY, "an explicit major release with no entries"),
    ("0.2.2", CHANGELOG.replace("## 0.2.1", "## 0.2.2"), "a heading that exists"),
    ("0.2.2", CHANGELOG + "\n## 0.2.2", "a heading that exists, last in the file"),
]:
    status, _, files = run(bump, changelog)
    check(f"{why}: exit", status, 1)
    check(f"{why}: Cargo.toml", files["Cargo.toml"], MANIFEST.format(v="0.2.1"))
    check(f"{why}: CHANGELOG.md", files["CHANGELOG.md"], changelog)

sys.exit(1 if failed else 0)
