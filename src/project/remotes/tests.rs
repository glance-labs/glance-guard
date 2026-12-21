use super::*;
use crate::project::tests::write;
use crate::tests::Scratch;

fn remote(host: &str) -> String {
    format!("[remote \"origin\"]\n\turl = https://{host}/o/r.git\n")
}

fn urls_under(scratch: &Scratch, dir: &str) -> Vec<String> {
    urls(&machine::resolve(scratch.path(), dir))
}

#[test]
fn a_repository_is_found_from_any_directory_inside_it() {
    let scratch = Scratch::new();
    write(&scratch, "repo/.git/config", remote("plain.example"));
    write(&scratch, "repo/a/b/file", "");
    let want = ["https://plain.example/o/r.git"];
    assert_eq!(urls_under(&scratch, "repo"), want);
    assert_eq!(urls_under(&scratch, "repo/a/b"), want);
    assert_eq!(urls_under(&scratch, "repo/a/missing"), want);
}

#[test]
fn the_nearest_repository_is_the_only_one_read() {
    let scratch = Scratch::new();
    write(&scratch, "repo/.git/config", remote("outer.example"));
    write(&scratch, "repo/inner/.git/config", "[core]\n");
    write(&scratch, "repo/broken/.git", "not a pointer");
    write(&scratch, "repo/deep/.git/config", remote("deep.example"));
    let deep = "x/".repeat(MAX_LEVELS);
    write(&scratch, &format!("repo/deep/{deep}file"), "");
    for dir in ["repo/inner", "repo/broken", &format!("repo/deep/{deep}")] {
        assert_eq!(urls_under(&scratch, dir), [""; 0], "{dir}");
    }
}

#[test]
fn a_submodule_and_a_linked_worktree_are_followed_to_their_config() {
    let scratch = Scratch::new();
    write(&scratch, "repo/.git/config", remote("shared.example"));
    write(&scratch, "repo/.git/worktrees/wt/commondir", "../..\n");
    write(
        &scratch,
        "repo/.git/modules/sub/config",
        remote("sub.example"),
    );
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
fn a_file_too_large_or_missing_names_no_remote() {
    let scratch = Scratch::new();
    let padding = format!("# {}\n", "x".repeat(MAX_FILE as usize));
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
