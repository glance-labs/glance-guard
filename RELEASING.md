# Releasing Glance guard

A release is a GitHub release with one binary per platform, `LICENSE`,
`THIRD_PARTY_NOTICES.md` and a `SHA256SUMS` file, and the same version of the
`glance-guard` crate on crates.io. GitHub Actions builds and publishes both.
Nothing is published to npm.

Releases are the maintainers' decision.

## 1. Prepare the release pull request

Every user-visible change should already be under `## Unreleased` in
`CHANGELOG.md`, under a `###` group. An entry is a paragraph that opens with a
bold headline, one sentence that stands alone, and then gives the detail. The
release notes show only the headlines. Then run **Actions → Prepare Release**, or:

```
gh workflow run prepare-release.yml --repo glance-labs/glance-guard -f bump=minor
```

`bump` is `patch`, `minor`, `major` or a version such as `0.3.0`, with an
optional `-rc.N`, as in `minor-rc.1`. From a release candidate, any keyword
gives its release. `dry-run` shows the change without pushing it. Only the
`maintainers` team can run it.

The workflow sets the version in `Cargo.toml` and `Cargo.lock`, and moves the
entries under `## Unreleased`, and those of the release's candidates, to
`## X.Y.Z`. It refuses a version that isn't greater, and a minor or major
release with no entries. It opens the pull request `chore: Release vX.Y.Z`, and
starts CI and Build on it, macOS included.

Merge the pull request once CI and Build are green. Merging publishes nothing.

## 2. Publish the GitHub release

```
gh release create vX.Y.Z --repo glance-labs/glance-guard \
  --target <merged commit on main> --title vX.Y.Z --generate-notes
```

Publishing starts `.github/workflows/release.yml`:

| Job | What it does |
|---|---|
| `validate` | The tag is `v` + the `Cargo.toml` version, the changelog has its heading, and the commit is on `main`. Summarizes the version's `CHANGELOG.md` section with `scripts/release_prep.py notes` |
| `ci` | All of `ci.yml`, on the tag |
| `build` | All of `build.yml`: builds the four binaries, runs each one, adds the two license files, and writes `SHA256SUMS` |
| `attach` | Uploads the binaries, the license files and `SHA256SUMS` to the release, replacing any already there. Then writes the release notes: GitHub's generated notes, the summary's headlines with a link to the full section at the tag, then the commits link |
| `publish` | Publishes the crate to crates.io |

The release has no binaries until `attach` finishes.

| Platform | arm64 | x64 |
|---|---|---|
| macOS | `glance-guard-aarch64-apple-darwin` | None |
| Linux | `glance-guard-aarch64-unknown-linux-musl` | `glance-guard-x86_64-unknown-linux-musl` |
| Windows | None | `glance-guard-x86_64-pc-windows-msvc.exe` |

The binaries are not code-signed or notarized.

## 3. If a run fails

- **A network error:** re-run the failed jobs.
- **`publish`:** the binaries are already out, so leave the release alone. Re-run
  the job, or fix the cause and release the next version.
- **Anything else:** delete the release and its tag with
  `gh release delete vX.Y.Z --cleanup-tag`, fix `main` through a pull request,
  and publish the release again.

A re-run of `attach` replaces the release's binaries and rewrites its notes.
Whether to replace binaries people may have downloaded is the maintainers'
call. crates.io allows no such thing: a published version can be yanked, but
never replaced or deleted.

To rehearse the build on any branch, run
`gh workflow run build.yml --ref <branch>`.
