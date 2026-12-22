//! Stamps the binary with the tag and commit it was built from, for `guard status`.
//!
//! It never fails a build: with no commit to read, the build is `unknown`.

use std::path::Path;
use std::process::Command;

fn main() {
    // `cargo publish` leaves the commit in this file, and the crate has no `.git`.
    let packaged = std::fs::read_to_string(".cargo_vcs_info.json").ok();
    let packaged = packaged.and_then(|info| {
        let (_, sha) = info.split_once("\"sha1\"")?;
        Some(sha.split('"').nth(1)?.get(..12)?.to_owned())
    });
    // `v0.3.0` on a tag, `v0.3.0-4-g0123456789ab` after one, or only the commit.
    let describe = ["describe", "--tags", "--always", "--abbrev=12"];
    let build = packaged.or_else(|| git(&describe));
    let build = build.unwrap_or_else(|| "unknown".to_owned());
    println!("cargo::rustc-env=GLANCE_BUILD={build}");
    // It changes on every commit and checkout.
    if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
        println!("cargo::rerun-if-changed={log}");
        println!("cargo::rerun-if-changed=build.rs");
    }
}

fn git(args: &[&str]) -> Option<String> {
    // Without one of its own, this source lies inside some other repository.
    if !Path::new(".git").exists() {
        return None;
    }
    let out = Command::new("git").args(args).output().ok()?;
    let text = String::from_utf8(out.stdout).ok()?;
    out.status.success().then(|| text.trim().to_owned())
}
