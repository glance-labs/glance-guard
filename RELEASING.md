# Releasing Glance guard

A release is a GitHub release with one binary per platform, `LICENSE`,
`THIRD_PARTY_NOTICES.md` and a `SHA256SUMS` file, and the same version of the
`glance-guard` crate on crates.io. GitHub Actions builds and publishes both.
Nothing is published to npm.

Releases are the maintainers' decision.

## 1. Prepare the release pull request

Every user-visible change should already be under `## Unreleased` in
`CHANGELOG.md`. If one is missing, add it on `main` first.

Run **Actions → Prepare Release**, or:

```
gh workflow run prepare-release.yml --repo glance-labs/glance-guard -f bump=minor
```

`bump` is `patch`, `minor`, `major` or a version such as `0.3.0`, each with an
optional `-rc.N` for a release candidate, as in `minor-rc.1`. From a release
candidate, any keyword gives its release: from `0.3.0-rc.1`, `minor` gives
`0.3.0`. The first release names its version,
`bump=0.3.0`, because `minor` from `0.0.0` would give `0.1.0`. With `dry-run`
set, the run summary shows the change, and nothing is pushed. Only a member of
the `maintainers` team can run it: the workflow checks the team with the
`MAINTAINERS_READ_TOKEN` organization secret.

The workflow runs `scripts/release_prep.py`. It sets `version` in `Cargo.toml`
and `Cargo.lock`, and moves the entries under `## Unreleased` to a new
`## X.Y.Z` heading. A release also takes in the sections of its own release
candidates, newest first, so the CHANGELOG has one section per release. It
refuses a version that is not greater than the current one. A minor or major
release needs entries, under `## Unreleased` or under one of its release
candidates. A patch or a release candidate may have none. It
then pushes `release/vX.Y.Z`, opens the pull request `chore: Release vX.Y.Z`,
and starts CI and Build on the branch, with macOS. If `release/vX.Y.Z` already
exists, it stops without changing anything.

Merge the pull request once CI and Build are green. Merging publishes nothing.

## 2. Publish the GitHub release

```
gh release create vX.Y.Z --repo glance-labs/glance-guard \
  --target <merged commit on main> --title vX.Y.Z --generate-notes
```

Publishing starts `.github/workflows/release.yml`:

| Job | What it does |
|---|---|
| `validate` | The tag is `v` + the `Cargo.toml` version, the changelog has its heading, and the commit is on `main` |
| `ci` | All of `ci.yml`, on the tag |
| `build` | All of `build.yml`: builds the four binaries, runs each one, adds the two license files, and writes `SHA256SUMS` |
| `attach` | Uploads the binaries, the license files and `SHA256SUMS` to the release |
| `publish` | Publishes the crate to crates.io, once [that is set up](#setting-up-cratesio) |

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

Never replace a binary on a release that people may have downloaded. Release the
next version instead. crates.io enforces the same rule: a published version can
be yanked, but never replaced or deleted.

To rehearse the build on any branch, run
`gh workflow run build.yml --ref <branch>`.

## Setting up crates.io

The `glance-guard` crate exists on crates.io already, from a placeholder that a
maintainer published by hand, so the workflow can publish every version. Once:

1. In the crate's settings on crates.io, under Trusted Publishing, add the
   GitHub repository `glance-labs/glance-guard` with the workflow file
   `release.yml`.
2. Turn the `publish` job on:
   `gh variable set PUBLISH_CRATE --body true --repo glance-labs/glance-guard`.

Until both are done, a release gets its binaries but no crate.
