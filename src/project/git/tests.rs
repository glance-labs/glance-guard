use super::*;
use crate::project::tests::write;
use crate::tests::Scratch;

fn remote(host: &str) -> String {
    format!("[remote \"origin\"]\n\turl = https://{host}/o/r.git\n")
}

/// A repository at `dir` with a remote at `host`.
fn repository(scratch: &Scratch, dir: &str, host: &str) {
    write(scratch, &format!("{dir}/HEAD"), "ref: refs/heads/main\n");
    write(scratch, &format!("{dir}/config"), remote(host));
}

/// The remotes around `dir`, for the user who owns the scratch directory.
fn urls_under(scratch: &Scratch, dir: &str) -> Vec<String> {
    remote_urls(&machine::resolve(scratch.path(), dir), scratch.path())
}

#[test]
fn a_repository_is_found_from_any_directory_inside_it() {
    let scratch = Scratch::new();
    repository(&scratch, "repo/.git", "plain.example");
    write(&scratch, "repo/a/b/file", "");
    let want = ["https://plain.example/o/r.git"];
    assert_eq!(urls_under(&scratch, "repo"), want);
    assert_eq!(urls_under(&scratch, "repo/a/b"), want);
    assert_eq!(urls_under(&scratch, "repo/a/missing"), want);
}

#[test]
fn the_nearest_dot_git_is_the_only_one_read() {
    let scratch = Scratch::new();
    repository(&scratch, "repo/.git", "outer.example");
    write(&scratch, "repo/inner/.git/HEAD", "");
    write(&scratch, "repo/inner/.git/config", "[core]\n");
    write(&scratch, "repo/no-head/.git/config", remote("fake.example"));
    write(&scratch, "repo/empty/.git/x", "");
    write(&scratch, "repo/broken/.git", "not a pointer");
    for pointer in ["gitdir:../.git", "gitdir:  ../.git", " gitdir: ../.git"] {
        write(&scratch, "repo/pointer/.git", pointer);
        assert_eq!(urls_under(&scratch, "repo/pointer"), [""; 0], "{pointer}");
    }
    repository(&scratch, "repo/deep/.git", "deep.example");
    let deep = "x/".repeat(MAX_LEVELS);
    write(&scratch, &format!("repo/deep/{deep}file"), "");
    let deep = format!("repo/deep/{deep}");
    for dir in [
        "repo/inner",
        "repo/no-head",
        "repo/empty",
        "repo/broken",
        &deep,
    ] {
        assert_eq!(urls_under(&scratch, dir), [""; 0], "{dir}");
    }
}

#[test]
fn a_submodule_and_a_linked_worktree_are_followed_to_their_config() {
    let scratch = Scratch::new();
    repository(&scratch, "repo/.git", "shared.example");
    write(&scratch, "repo/.git/worktrees/wt/HEAD", "");
    write(&scratch, "repo/.git/worktrees/wt/commondir", "../..\n");
    repository(&scratch, "repo/.git/modules/sub", "sub.example");
    write(&scratch, "repo/sub/.git", "gitdir: ../.git/modules/sub\n");
    let absolute = machine::resolve(scratch.path(), "repo/.git/worktrees/wt");
    write(&scratch, "wt/.git", format!("gitdir: {absolute}\n"));
    write(&scratch, "wt/src/file", "");
    assert_eq!(
        urls_under(&scratch, "repo/sub"),
        ["https://sub.example/o/r.git"]
    );
    assert_eq!(
        urls_under(&scratch, "wt/src"),
        ["https://shared.example/o/r.git"]
    );
}

#[test]
fn a_pointer_to_another_machine_is_not_opened() {
    let scratch = Scratch::new();
    repository(&scratch, "repo/.git", "shared.example");
    write(&scratch, "repo/.git/worktrees/wt/HEAD", "");
    let inside = machine::resolve(scratch.path(), "repo/.git/worktrees/wt");
    write(&scratch, "wt/.git", format!("gitdir: {inside}\n"));
    for share in [
        "//host.invalid/share/x",
        "\\\\host.invalid\\share\\x",
        "/\\host.invalid/x",
    ] {
        write(&scratch, "direct/.git", format!("gitdir: {share}\n"));
        assert_eq!(urls_under(&scratch, "direct"), [""; 0], "{share}");
        write(&scratch, "repo/.git/worktrees/wt/commondir", share);
        assert_eq!(urls_under(&scratch, "wt"), [""; 0], "{share}");
    }
    assert!(local("/one/slash").is_some() && local("../relative").is_some());
}

#[test]
fn a_file_too_large_or_missing_names_no_remote() {
    let scratch = Scratch::new();
    let padding = format!("# {}\n", "x".repeat(MAX_FILE as usize));
    repository(&scratch, "large/.git", "large.example");
    write(
        &scratch,
        "large/.git/config",
        remote("large.example") + &padding,
    );
    write(&scratch, "empty/.git/HEAD", "");
    write(&scratch, "pointer/.git", format!("gitdir: {padding}"));
    write(&scratch, "nowhere/.git", "gitdir: /nowhere/at/all\n");
    for dir in ["large", "empty", "pointer", "nowhere"] {
        assert_eq!(urls_under(&scratch, dir), [""; 0], "{dir}");
    }
}

#[cfg(unix)]
mod owner {
    use super::*;
    use std::os::unix::fs::symlink;

    fn at(scratch: &Scratch, name: &str) -> String {
        machine::resolve(scratch.path(), name)
    }

    #[test]
    fn a_repository_of_another_user_or_of_an_unknown_one_names_no_remote() {
        let scratch = Scratch::new();
        repository(&scratch, "repo/.git", "plain.example");
        let dir = at(&scratch, "repo");
        assert_eq!(remote_urls(&dir, scratch.path()).len(), 1);
        assert_eq!(remote_urls(&dir, "/nowhere/at/all"), [""; 0], "no home");
        // To a user who owns none of the files, they are another user's. As root the
        // test would own `/` too.
        if machine::owner(Path::new("/")) != machine::owner(Path::new(&dir)) {
            assert_eq!(remote_urls(&dir, "/"), [""; 0], "another user's");
        }
    }

    /// Another user can make a link to the owner's files, but not a file of the owner's.
    #[test]
    fn a_link_to_the_users_own_repository_names_no_remote() {
        let scratch = Scratch::new();
        repository(&scratch, "real/.git", "real.example");
        assert_eq!(urls_under(&scratch, "real").len(), 1);

        write(&scratch, "dot-git/x", "");
        symlink(at(&scratch, "real/.git"), at(&scratch, "dot-git/.git")).expect("a link");
        write(&scratch, "parent/x", "");
        symlink(at(&scratch, "real"), at(&scratch, "parent/repo")).expect("a link");
        for file in ["HEAD", "config"] {
            repository(&scratch, &format!("{file}/.git"), "real.example");
            let link = at(&scratch, &format!("{file}/.git/{file}"));
            fs::remove_file(&link).expect("it was written");
            symlink(at(&scratch, &format!("real/.git/{file}")), link).expect("a link");
        }
        repository(&scratch, "hard/.git", "real.example");
        fs::remove_file(at(&scratch, "hard/.git/config")).expect("it was written");
        let linked = fs::hard_link(
            at(&scratch, "real/.git/config"),
            at(&scratch, "hard/.git/config"),
        );
        linked.expect("a hard link");
        // The link gave the real config a second name, so it is refused as well.
        for dir in ["dot-git", "parent/repo", "HEAD", "config", "hard", "real"] {
            assert_eq!(urls_under(&scratch, dir), [""; 0], "{dir}");
        }
    }

    #[test]
    fn a_pointer_or_a_shared_directory_that_is_a_link_names_no_remote() {
        let scratch = Scratch::new();
        repository(&scratch, "real/.git", "real.example");
        write(&scratch, "real/.git/worktrees/wt/HEAD", "");
        write(&scratch, "real/.git/worktrees/wt/commondir", "../..\n");
        write(&scratch, "wt/.git", "gitdir: ../real/.git/worktrees/wt\n");
        assert_eq!(urls_under(&scratch, "wt").len(), 1);

        symlink(at(&scratch, "real/.git"), at(&scratch, "link")).expect("a link");
        write(&scratch, "to-link/.git", "gitdir: ../link\n");
        write(
            &scratch,
            "real/.git/worktrees/wt/commondir",
            "../../../../link\n",
        );
        write(&scratch, "pointer/x", "");
        symlink(at(&scratch, "wt/.git"), at(&scratch, "pointer/.git")).expect("a link");
        for dir in ["to-link", "wt", "pointer"] {
            assert_eq!(urls_under(&scratch, dir), [""; 0], "{dir}");
        }
    }
}
