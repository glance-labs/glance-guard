use super::*;

#[test]
fn windows_names_match_in_any_case_and_others_do_not() {
    assert!(same_on(true, ".CLAUDE", ".claude"));
    assert!(same_on(true, "C:", "c:"));
    assert!(same_on(true, "É", "é"));
    assert!(!same_on(false, ".CLAUDE", ".claude"));
    assert!(same_on(false, ".claude", ".claude"));
}

#[test]
fn windows_paths_split_at_both_separators() {
    let names = ["C:", "a", "b", "c.md"];
    assert_eq!(segments_on(true, r"C:\a/b\c.md"), names);
    assert_eq!(segments_on(true, r"C:\a\\b\c.md\"), names);
    assert_eq!(segments_on(false, r"/a\b/c.md"), [r"a\b", "c.md"]);
}

#[test]
fn a_drive_letter_makes_a_windows_path_absolute() {
    for path in [r"C:\a", "c:/a", r"\a", "/a", r"\\server\share"] {
        assert!(is_absolute_on(true, path), "{path}");
    }
    // `C:a` starts from the drive's own working directory.
    for path in ["C:a", "C:", "a", "", "1:/a", "é:/a", r".\a"] {
        assert!(!is_absolute_on(true, path), "{path}");
    }
    assert!(is_absolute_on(false, "/a"));
    assert!(!is_absolute_on(false, r"C:\a") && !is_absolute_on(false, r"\a"));
}

#[test]
fn a_folder_holds_whole_names_only() {
    let path = segments("/a/b/c");
    assert_eq!(below(&path, "/a/b"), Some(&["c"][..]));
    assert_eq!(below(&path, "/a/b/c/"), Some(&[][..]));
    assert_eq!(below(&path, "/a/b/c/d"), None);
    assert_eq!(below(&segments("/a/bb"), "/a/b"), None);
    assert!(is_under(&path, "/a") && !is_under(&path, "/"));
}

#[test]
fn a_git_hook_folder_is_read_at_any_depth_of_a_submodule() {
    let reads = |path: &str| under_git_hooks(&segments(path));
    assert!(reads("/p/.git/hooks/pre-commit"));
    assert!(reads("/p/.git/modules/vendor/lib/hooks/pre-commit"));
    assert!(reads("/p/.git/modules/hooks/hooks/pre-commit"));
    assert!(!reads("/p/.git/modules/hooks/config"));
    assert!(!reads("/p/.git/modules/sub/config"));
    assert!(!reads("/p/hooks/.git/config"));
}

#[test]
fn a_git_config_is_known_in_a_repository_and_a_worktree() {
    let reads = |path: &str| is_git_config(&segments(path));
    assert!(reads("/p/.git/config") && reads("/p/.git/commondir"));
    assert!(reads("/p/.git/worktrees/w/commondir"));
    assert!(reads("/p/.git") && reads("/p/sub/.git"));
    assert!(reads("/p/.git/modules/sub/config"));
    assert!(reads("/p/.git/modules/vendor/lib/config"));
    assert!(reads("/p/.git/modules/a/modules/b/config"));
    assert!(reads("/p/.git/modules/hooks/config"));
    assert!(reads("/p/.git/modules/sub/worktrees/w/commondir"));
    for path in [
        "/p/.git/modules/config",
        "/p/.git/HEAD",
        "/p/.git/hooks/config",
        "/p/.git/refs/heads/config",
        "/p/config",
        "/p/.git-old/config",
    ] {
        assert!(!reads(path), "{path}");
    }
}

#[test]
fn only_the_last_extension_counts() {
    assert!(has_extension("a.b.sh", &SCRIPTS) && has_extension(".sh", &SCRIPTS));
    for name in ["sh", "a.sh.md", "a.sh ", "a.sh\n", "a.", ""] {
        assert!(!has_extension(name, &SCRIPTS), "{name:?}");
    }
}

#[test]
fn an_agent_folder_is_known_by_its_name_whatever_its_case() {
    // The lookup lowers the name it is given, so the table has to be lower case.
    let lower = |name: &&str| name.starts_with('.') && **name == name.to_lowercase();
    assert!(AGENT_FOLDERS.is_sorted() && AGENT_FOLDERS.iter().all(lower));
    for name in [
        ".agents", ".AGENTS", ".claude", ".pi", ".kiro", ".Trae-CN", ".codex.", ".Pi..",
    ] {
        assert!(is_agent_folder(name), "{name}");
    }
    // A dot name that is not a plain name may be any of them.
    for name in [
        ".cod*",
        ".[c]odex",
        ".cache?",
        ".cod\"\"*",
        ".@(codex)",
        ".agents ",
        ".agent\u{17f}",
        ".$X",
    ] {
        assert!(is_agent_folder(name), "{name}");
    }
    for name in [
        ".git", ".cache", ".venv", ".foo", ".agents2", ".cache.", "...", ".", "..", "", "src",
        "agents", "agent?", "?agents", "*",
    ] {
        assert!(!is_agent_folder(name), "{name}");
    }
}
