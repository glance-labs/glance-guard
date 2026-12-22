//! Stamps the binary with the commit it was built from, and with what is wrong with
//! that commit, if anything. `src/build.rs` reads both.
//!
//! It never fails a build: without a repository the commit is unknown.

use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

/// What the binary is made from. A change to any other file does not make a build dirty.
const INPUTS: [&str; 6] = [
    "src",
    "build.rs",
    "Cargo.toml",
    "Cargo.lock",
    "rust-toolchain.toml",
    ".cargo",
];

/// `main` of any remote, as a fork's own can be behind.
const MAIN: &str = "refs/remotes/*/main";

fn main() {
    let root = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("cargo sets it"));
    let (commit, problem) = stamp(&root);
    println!("cargo::rustc-env=GLANCE_BUILD_COMMIT={commit}");
    println!("cargo::rustc-env=GLANCE_BUILD_PROBLEM={problem}");
    // `logs/HEAD` changes on a commit, when `HEAD` itself still names the same branch.
    //
    // ponytail: a fetch that moves `main` onto the built commit is not seen, so the build
    // stays "not merged" until an input or `HEAD` changes. Watch the refs if that misleads.
    let heads = ["HEAD", "logs/HEAD"]
        .iter()
        .filter_map(|name| git(&root, &["rev-parse", "--git-path", name]));
    for path in INPUTS.map(str::to_owned).into_iter().chain(heads) {
        // Cargo would run this again on every build for a path that does not exist.
        if root.join(&path).exists() {
            println!("cargo::rerun-if-changed={path}");
        }
    }
}

/// The commit `root` is at, and why its rules may not be the shipped ones. Each is
/// empty when there is nothing to say.
pub(crate) fn stamp(root: &Path) -> (String, String) {
    // Only a repository of its own: an unpacked crate can lie inside another one.
    if !root.join(".git").exists() {
        return packaged(root);
    }
    let refs = |args: &[&str]| git(root, &[&["for-each-ref", "--count=1"], args].concat());
    // An untracked module is compiled in too, whatever the owner's git config hides.
    let status = ["status", "--porcelain", "--untracked-files=normal", "--"];
    let (Some(commit), Some(changes), Some(main), Some(shipped)) = (
        git(root, &["rev-parse", "--short=12", "HEAD"]),
        git(root, &[&status[..], &INPUTS[..]].concat()),
        refs(&[MAIN]),
        // A release is built from a checkout that has its tag and no branch.
        refs(&["--contains=HEAD", MAIN, "refs/tags/v*"]),
    ) else {
        // Windows git cannot follow a worktree that WSL made, for one.
        let problem = "git could not read its checkout, source";
        return (String::new(), format!("{problem} {}", source_hash(root)));
    };
    // `cargo install --git` leaves no `main` to compare with, so nothing is said of it.
    let unmerged = !main.is_empty() && shipped.is_empty();
    let problem = match (unmerged, changes.is_empty()) {
        (false, true) => "",
        (false, false) => "with uncommitted changes",
        (true, true) => "not merged to main",
        (true, false) => "not merged to main, with uncommitted changes",
    };
    let mut problem = problem.to_owned();
    if !changes.is_empty() {
        problem += &format!(" {}", source_hash(root));
    }
    (commit, problem)
}

/// Tells apart two builds that git cannot, by every byte of [`INPUTS`].
fn source_hash(root: &Path) -> String {
    let mut hash = DefaultHasher::new();
    let mut left: Vec<PathBuf> = INPUTS.iter().map(|name| root.join(name)).collect();
    while let Some(path) = left.pop() {
        if let Ok(entries) = fs::read_dir(&path) {
            let mut entries: Vec<_> = entries.flatten().map(|entry| entry.path()).collect();
            entries.sort();
            left.extend(entries);
        } else if let Ok(bytes) = fs::read(&path) {
            path.strip_prefix(root).unwrap_or(&path).hash(&mut hash);
            bytes.hash(&mut hash);
        }
    }
    format!("{:08x}", hash.finish() as u32)
}

/// [`stamp`] for a crate from crates.io, where `cargo publish` left the commit in a file.
fn packaged(root: &Path) -> (String, String) {
    let info = fs::read_to_string(root.join(".cargo_vcs_info.json")).unwrap_or_default();
    let sha = info.split_once("\"sha1\"").map_or("", |(_, rest)| rest);
    let commit = sha.split('"').nth(1).unwrap_or_default();
    let commit = commit.chars().take(12).collect();
    let problem = match info.contains("\"dirty\": true") {
        true => "with uncommitted changes",
        false => "",
    };
    (commit, problem.to_owned())
}

/// What `git` prints in `dir`, or `None` when it fails.
pub(crate) fn git(dir: &Path, args: &[&str]) -> Option<String> {
    let mut git = Command::new("git");
    // A git hook that builds sets these, and they would name another repository or index.
    for name in ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE"] {
        git.env_remove(name);
    }
    let out = git.arg("--no-optional-locks").arg("-C").arg(dir).args(args);
    let out = out.output().ok().filter(|out| out.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}
