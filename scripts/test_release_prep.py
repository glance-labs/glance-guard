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


def run(
    bump: str, changelog: str = CHANGELOG, current: str = "0.2.1", **files: str
) -> tuple[int, str, dict[str, str]]:
    """The exit status, the version printed or the error, and each file after the run. `files`
    replaces `Cargo.toml` or `Cargo.lock` by name, with `_` for the `.`."""
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        (root / "Cargo.toml").write_text(files.get("Cargo_toml", MANIFEST.format(v=current)))
        (root / "Cargo.lock").write_text(files.get("Cargo_lock", LOCK.format(v=current)))
        (root / "CHANGELOG.md").write_text(changelog)
        arguments = [bump, root] if bump else []
        done = subprocess.run([sys.executable, SCRIPT, *arguments], capture_output=True, text=True)
        after = {name: (root / name).read_text() for name in ("Cargo.toml", "Cargo.lock", "CHANGELOG.md")}
        return done.returncode, done.stdout.strip() or done.stderr.strip(), after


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
# From a release candidate, any keyword finishes that release.
for bump in ("major", "patch"):
    status, version, _ = run(bump, current="0.3.0-rc.1")
    check(f"{bump} after an rc", (status, version), (0, "0.3.0"))
# A release takes in the sections of its release candidates, newest first, and may
# ship with no entries of its own when they have some.
WITH_RC = (
    "# Changelog\n\n## Unreleased\n\n- Last.\n\n## 0.3.0-rc.2\n\n- Second.\n\n"
    "## 0.3.0-rc.1\n\n- First.\n\n## 0.2.1\n\n- Older.\n"
)
status, version, files = run("minor", WITH_RC, current="0.3.0-rc.2")
check("a release after its rcs", (status, version), (0, "0.3.0"))
check(
    "a release after its rcs: CHANGELOG.md",
    files["CHANGELOG.md"],
    "# Changelog\n\n## Unreleased\n\n## 0.3.0\n\n- Last.\n- Second.\n- First.\n\n## 0.2.1\n\n- Older.\n",
)
status, version, _ = run("minor", WITH_RC.replace("- Last.\n\n", ""), current="0.3.0-rc.2")
check("a release with entries only in its rcs", (status, version), (0, "0.3.0"))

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
    ("minor-rc.", CHANGELOG, "an empty rc number"),
    ("minor-rc.²", CHANGELOG, "an rc number that is no decimal"),
    ("0.3.0-rc.01", CHANGELOG, "an rc number with a leading zero"),
    ("0.3.0-beta.1", CHANGELOG, "a pre-release other than rc"),
    ("0.3.0+build", CHANGELOG, "build metadata"),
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

# Refused too: a minor release whose candidates had no entries either, no bump at all,
# and files that lack what the script changes.
EMPTY_RC = "# Changelog\n\n## Unreleased\n\n## 0.3.0-rc.1\n\n## 0.2.1\n\n- Older.\n"
NO_VERSION = '[package]\nname = "glance-guard"\n'
for why, (status, _, files), manifest in [
    ("an rc with no entries either", run("minor", EMPTY_RC, current="0.3.0-rc.1"), MANIFEST.format(v="0.3.0-rc.1")),
    ("no bump", run(""), MANIFEST.format(v="0.2.1")),
    ("no version in Cargo.toml", run("patch", Cargo_toml=NO_VERSION), NO_VERSION),
    ("no Unreleased heading", run("patch", "# Changelog\n\n## 0.2.1\n"), MANIFEST.format(v="0.2.1")),
    ("no crate in Cargo.lock", run("patch", Cargo_lock='[[package]]\nname = "regex"\nversion = "1.0.0"\n'), MANIFEST.format(v="0.2.1")),
]:
    check(f"{why}: exit", status, 1)
    check(f"{why}: Cargo.toml", files["Cargo.toml"], manifest)

# An error names what is wrong, in the words that were typed.
for bump, changelog, want in [
    ("minor-rc.01", CHANGELOG, "'minor-rc.01'"),
    ("minor", EMPTY, "release candidates are empty"),
]:
    _, error, _ = run(bump, changelog)
    check(f"{bump} error", want in error, True)

# A release merges the `###` groups of its release candidates: the text above them first,
# then each heading once, with the newest entries first under it.
GROUPED = (
    "# Changelog\n\n## Unreleased\n\n### Fixed\n\n**Third.**\n\n## 0.3.0-rc.1\n\nAbove.\n\n"
    "### Added\n\n**First.**\n\n### Fixed\n\n**Second.** Detail.\n\n## 0.2.1\n\n- Older.\n"
)
status, version, files = run("minor", GROUPED, current="0.3.0-rc.1")
check("a release after grouped rcs", (status, version), (0, "0.3.0"))
check(
    "a release after grouped rcs: CHANGELOG.md",
    files["CHANGELOG.md"],
    "# Changelog\n\n## Unreleased\n\n## 0.3.0\n\nAbove.\n\n### Fixed\n\n**Third.**\n\n**Second.** Detail.\n\n"
    "### Added\n\n**First.**\n\n## 0.2.1\n\n- Older.\n",
)


def notes(version: str, changelog: str, repository: str = "https://github.com/o/r") -> tuple[int, str]:
    """The exit status, and the summary printed or the error, of `notes VERSION`."""
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        (root / "Cargo.toml").write_text(MANIFEST.format(v="0.3.0") + f'repository = "{repository}"\n')
        (root / "CHANGELOG.md").write_text(changelog)
        done = subprocess.run([sys.executable, SCRIPT, "notes", version, root], capture_output=True, text=True)
        return done.returncode, done.stdout or done.stderr.strip()


# The summary keeps the text above the groups and each entry's bold headline, unwrapped,
# and leaves out the detail and a group with no headline.
SECTION = (
    "# Changelog\n\n## Unreleased\n\n**Not yet.**\n\n## 0.3.0\n\nWhat it is,\nin two lines.\n\n"
    "### Fixed\n\n**A headline\nthat wraps.** Its detail\ngoes on.\n- And a list.\n\n**Two.**\n\n"
    "### Empty\n\nOnly prose.\n\n## 0.2.1\n\n- Older.\n"
)
SUMMARY = (
    "## Changelog\n\nHighlights. Each entry's full explanation is in "
    "[CHANGELOG.md](https://github.com/o/r/blob/v0.3.0/CHANGELOG.md#030).\n\n"
    "What it is, in two lines.\n\n### Fixed\n\n- A headline that wraps.\n- Two.\n"
)
for version in ("0.3.0", "v0.3.0"):
    check(f"notes {version}", notes(version, SECTION), (0, SUMMARY))
check("notes with a .git repository", notes("0.3.0", SECTION, "https://github.com/o/r.git"), (0, SUMMARY))
check(
    "notes of an empty section",
    notes("0.3.0", "# Changelog\n\n## Unreleased\n\n## 0.3.0\n\n## 0.2.1\n"),
    (0, "## Changelog\n\nNo user-facing changes are listed for this version.\n"),
)
# A plain list that opens a group, or the section, shows as that list.
LINK = "## Changelog\n\nHighlights. Each entry's full explanation is in [CHANGELOG.md](https://github.com/o/r/blob/v0.3.0/CHANGELOG.md#030).\n\n"
check(
    "notes of a group that is a plain list",
    notes("0.3.0", "# Changelog\n\n## 0.3.0\n\n### Fixed\n\n- A.\n- B\n  wraps.\n\nDetail.\n"),
    (0, LINK + "### Fixed\n\n- A.\n- B wraps.\n"),
)
check(
    "notes of a section that is a plain list",
    notes("0.3.0", "# Changelog\n\n## 0.3.0\n\n- A.\n- B.\n\n## 0.2.1\n"),
    (0, LINK + "- A.\n- B.\n"),
)
# Refused: a version with no section, and a repository that is not on GitHub.
for why, (status, error), want in [
    ("no section", notes("0.4.0", SECTION), "'## 0.4.0'"),
    ("not GitHub", notes("0.3.0", SECTION, "https://example.com/o/r"), "repository"),
]:
    check(f"notes, {why}", (status, want in error), (1, True))

sys.exit(1 if failed else 0)
