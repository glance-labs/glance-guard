use super::*;
use std::fs;
use std::path::{Path, PathBuf};

/// The package's build script, which is no part of the library.
#[allow(dead_code)]
#[path = "../../build.rs"]
mod script;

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
        script::git(&self.0, &args).unwrap_or_else(|| panic!("git {args:?} failed"));
    }

    fn problem(&self) -> String {
        let (commit, problem) = script::stamp(&self.0);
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
    // It is not in the binary.
    repo.write("README.md", "2");
    assert_eq!(repo.problem(), "");
    // A module nobody added yet is, although no file in git changed.
    repo.write("src/fresh.rs", "1");
    let fresh = repo.problem();
    assert!(fresh.starts_with("with uncommitted changes "), "{fresh}");
    repo.write("src/fresh.rs", "2");
    assert_ne!(repo.problem(), fresh);
    fs::remove_file(repo.0.join("src/fresh.rs")).expect("removed");
    assert_eq!(repo.problem(), "");

    repo.write("src/main.rs", "2");
    let dirty = repo.problem();
    assert!(dirty.starts_with("with uncommitted changes "), "{dirty}");
    assert_eq!(repo.problem(), dirty);
    // Two builds from one commit can hold different rules.
    repo.write("src/main.rs", "4");
    assert_ne!(repo.problem(), dirty);

    repo.git(&["commit", "-qam", "two"]);
    assert_eq!(repo.problem(), "not merged to main");
    repo.write("src/main.rs", "3");
    let both = "not merged to main, with uncommitted changes ";
    assert!(repo.problem().starts_with(both));
    repo.git(&["commit", "-qam", "three"]);
    // A release's checkout has its tag and no branch.
    repo.git(&["tag", "v9.9.9"]);
    assert_eq!(repo.problem(), "");
}

/// Windows git cannot follow the path in a worktree that WSL made.
#[test]
fn a_checkout_git_cannot_read_is_a_problem() {
    let broken = Checkout::new("broken");
    broken.write(".git", "gitdir: /no/such/repository");
    broken.write("src/main.rs", "1");
    let (commit, problem) = script::stamp(&broken.0);
    assert_eq!(commit, "");
    let says = "git could not read its checkout, source ";
    assert!(problem.starts_with(says), "{problem}");
    broken.write("src/main.rs", "2");
    assert_ne!(script::stamp(&broken.0).1, problem);
}

#[test]
fn a_package_is_stamped_from_the_file_cargo_publish_leaves() {
    let package = Checkout::new("package");
    let stamp = |dir: &Path| script::stamp(dir);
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

#[test]
fn only_a_build_with_a_problem_has_a_notice() {
    let build = |commit, problem| Build { commit, problem };
    for (build, name, has_notice) in [
        (build("", ""), "unknown commit", false),
        (build("abc", ""), "abc", false),
        (build("", "no git"), "unknown commit, no git", true),
        (
            build("abc", "not merged to main"),
            "abc, not merged to main",
            true,
        ),
    ] {
        assert_eq!(build.name(), name);
        let notice = build.notice();
        assert_eq!(notice.is_some(), has_notice, "{name}");
        assert!(notice.is_none_or(|notice| notice.contains(name)));
    }
}
