//! What the package's `build.rs` stamps, against real repositories.

#[allow(dead_code)]
#[path = "../build.rs"]
mod build;

use std::fs;
use std::path::{Path, PathBuf};

struct Checkout(PathBuf);

impl Checkout {
    fn new(name: &str) -> Self {
        let dir = format!("glance-stamp-{}-{name}", std::process::id());
        let dir = std::env::temp_dir().join(dir);
        fs::create_dir_all(dir.join("src")).expect("a directory");
        Self(dir)
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).expect("a file");
    }

    fn git(&self, args: &[&str]) {
        let owner = ["-c", "user.name=t", "-c", "user.email=t@example.invalid"];
        let plain = ["-c", "commit.gpgsign=false", "-c", "core.hooksPath="];
        let args = [&owner[..], &plain[..], args].concat();
        build::git(&self.0, &args).unwrap_or_else(|| panic!("git {args:?} failed"));
    }

    fn problem(&self) -> String {
        let (commit, problem) = build::stamp(&self.0);
        assert_eq!(commit.len(), 12, "{commit}");
        problem
    }
}

impl Drop for Checkout {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_build_is_shipped_when_it_is_clean_and_on_main_or_tagged() {
    let repo = Checkout::new("repo");
    repo.git(&["init", "-q"]);
    repo.write("src/main.rs", "1");
    repo.write("README.md", "1");
    repo.git(&["add", "."]);
    repo.git(&["commit", "-qm", "one"]);
    // `cargo install --git` builds from a checkout with no `main` to compare with.
    assert_eq!(repo.problem(), "");

    repo.git(&["update-ref", "refs/remotes/upstream/main", "HEAD"]);
    assert_eq!(repo.problem(), "");
    // Neither is in the binary.
    repo.write("README.md", "2");
    repo.write("src/untracked.txt", "1");
    assert_eq!(repo.problem(), "");
    repo.write("src/main.rs", "2");
    assert_eq!(repo.problem(), "with uncommitted changes");

    repo.git(&["commit", "-qam", "two"]);
    assert_eq!(repo.problem(), "not merged to main");
    repo.write("src/main.rs", "3");
    let both = "not merged to main, with uncommitted changes";
    assert_eq!(repo.problem(), both);
    repo.git(&["commit", "-qam", "three"]);
    // A release's checkout has its tag and no branch.
    repo.git(&["tag", "v9.9.9"]);
    assert_eq!(repo.problem(), "");
}

#[test]
fn a_package_is_stamped_from_the_file_cargo_publish_leaves() {
    let package = Checkout::new("package");
    let stamp = |dir: &Path| build::stamp(dir);
    assert_eq!(stamp(&package.0), (String::new(), String::new()));
    let info = |dirty: &str| {
        format!("{{\n  \"git\": {{\n    \"sha1\": \"0123456789abcdef0123\"{dirty}\n  }}\n}}")
    };
    package.write(".cargo_vcs_info.json", &info(""));
    assert_eq!(package.problem(), "");
    assert_eq!(stamp(&package.0).0, "0123456789ab");
    package.write(".cargo_vcs_info.json", &info(",\n    \"dirty\": true"));
    assert_eq!(package.problem(), "with uncommitted changes");
}
