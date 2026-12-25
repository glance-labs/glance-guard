//! Stamps the binary with the tag and commit it was built from.

use std::path::Path;
use std::process::Command;

fn main() {
    let git = |args: &[&str]| {
        let out = Command::new("git").args(args).output().ok()?;
        let text = String::from_utf8(out.stdout).ok()?;
        out.status.success().then(|| text.trim().to_owned())
    };
    let mut build = None;
    // An unpacked crate has no `.git`, and can lie inside some other repository.
    if Path::new(".git").exists() {
        // `v0.3.0` on a tag, `v0.3.0-4-g0123456789ab` after one.
        build = git(&["describe", "--tags", "--always", "--abbrev=12"]);
        // It changes on every commit and checkout.
        if let Some(log) = git(&["rev-parse", "--git-path", "logs/HEAD"]) {
            println!("cargo::rerun-if-changed={log}");
        }
    }
    let build = build.unwrap_or_else(|| concat!("v", env!("CARGO_PKG_VERSION")).to_owned());
    println!("cargo::rustc-env=GLANCE_BUILD={build}");
}
