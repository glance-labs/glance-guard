# Releasing Glance guard

A release is a GitHub release with one binary per platform, `LICENSE`,
`THIRD_PARTY_NOTICES.md` and a `SHA256SUMS` file, and the same version of the
`glance-guard` crate on crates.io. GitHub Actions builds and publishes both.
Nothing is published to npm.

Releases are the maintainers' decision.

## 1. Merge the release pull request

On a branch from `main`:

1. Set `version` in `Cargo.toml`, and run `cargo build` so that `Cargo.lock`
   follows.
2. In `CHANGELOG.md`, move the entries under `## Unreleased` to a new heading,
   `## X.Y.Z`.
3. Open a pull request titled `chore: Release vX.Y.Z`, with the `ci-macos` label.

Changing `Cargo.toml` makes the Build workflow build every platform on the
pull request, without attaching anything. Merge once it and CI are green.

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
| `publish` | Publishes the crate to crates.io, once [that is set up](#publishing-to-cratesio-for-the-first-time) |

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

## Publishing to crates.io for the first time

crates.io trusts a workflow only for a crate that already exists, so a
maintainer publishes the first version by hand. The repository has to be public
first, because the crate carries its source.

1. In the release pull request, point `repository` in `Cargo.toml` at the public
   repository and remove `publish = false`. CI's `package` job builds the crate
   from what crates.io would receive.
2. After the GitHub release is out, run `cargo publish --locked` on the tag, with
   a crates.io token that you revoke afterwards.
3. In the crate's settings on crates.io, under Trusted Publishing, add this
   repository and the workflow file `release.yml`.
4. Turn the `publish` job on:
   `gh variable set PUBLISH_CRATE --body true --repo glance-labs/glance-guard`.
