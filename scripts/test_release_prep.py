#!/usr/bin/env python3
"""Runs scripts/release_prep.py on a copy of a small project and checks each file."""

import subprocess
import sys
import tempfile
from pathlib import Path

SCRIPT = Path(__file__).with_name("release_prep.py")
MANIFEST = '[package]\nname = "glance-guard"\nversion = "0.2.1"\n\n[dependencies]\nregex = { version = "1" }\n'
LOCK = '[[package]]\nname = "glance-guard"\nversion = "0.2.1"\n\n[[package]]\nname = "regex"\nversion = "1.0.0"\n'
CHANGELOG = "# Changelog\n\n## Unreleased\n\n- A change.\n\n## 0.2.1\n\n- Older.\n"

failed = False


def run(bump: str, changelog: str = CHANGELOG) -> tuple[int, str, Path]:
    root = Path(tempfile.mkdtemp())
    (root / "Cargo.toml").write_text(MANIFEST)
    (root / "Cargo.lock").write_text(LOCK)
    (root / "CHANGELOG.md").write_text(changelog)
    done = subprocess.run([sys.executable, SCRIPT, bump, root], capture_output=True, text=True)
    return done.returncode, done.stdout.strip().splitlines()[-1] if done.stdout.strip() else done.stderr, root


def check(what: str, got: object, want: object) -> None:
    global failed
    if got != want:
        print(f"{what}: want {want!r}, got {got!r}", file=sys.stderr)
        failed = True


for bump, want in [("patch", "0.2.2"), ("minor", "0.3.0"), ("major", "1.0.0"), ("v0.3.0", "0.3.0")]:
    status, out, root = run(bump)
    check(f"{bump} exit", status, 0)
    check(f"{bump} version", out, want)
    check(f"{bump} Cargo.toml", (root / "Cargo.toml").read_text(), MANIFEST.replace('"0.2.1"', f'"{want}"'))
    check(f"{bump} Cargo.lock", (root / "Cargo.lock").read_text(), LOCK.replace('"0.2.1"', f'"{want}"', 1))
    check(
        f"{bump} CHANGELOG.md",
        (root / "CHANGELOG.md").read_text(),
        f"# Changelog\n\n## Unreleased\n\n## {want}\n\n- A change.\n\n## 0.2.1\n\n- Older.\n",
    )

# Refused: not greater, not a version, an empty Unreleased for a minor release, a heading that exists.
for bump, changelog in [
    ("0.2.1", CHANGELOG),
    ("0.1.0", CHANGELOG),
    ("next", CHANGELOG),
    ("minor", "# Changelog\n\n## Unreleased\n\n## 0.2.1\n"),
    ("0.2.2", CHANGELOG.replace("## 0.2.1", "## 0.2.2")),
]:
    status, _, root = run(bump, changelog)
    check(f"{bump} refused", status, 1)
    check(f"{bump} left Cargo.toml", (root / "Cargo.toml").read_text(), MANIFEST)

# A patch release may have no entries.
status, out, _ = run("patch", "# Changelog\n\n## Unreleased\n\n## 0.2.1\n")
check("empty patch", (status, out), (0, "0.2.2"))

sys.exit(1 if failed else 0)
