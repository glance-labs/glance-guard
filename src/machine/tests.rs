use super::*;

#[test]
fn dots_are_resolved_on_the_text_alone() {
    let base = if cfg!(windows) { r"C:\a\b" } else { "/a/b" };
    let up = if cfg!(windows) { r"C:\a\c" } else { "/a/c" };
    assert_eq!(resolve(base, "./../c/."), up);
    let root = if cfg!(windows) { r"C:\c" } else { "/c" };
    assert_eq!(resolve(base, "../../../../c"), root);
}

#[cfg(unix)]
#[test]
fn a_missing_path_still_follows_a_linked_parent() {
    let scratch = crate::tests::Scratch::new();
    let real = format!("{}/real", scratch.path());
    std::fs::create_dir(&real).expect("a directory");
    let link = format!("{}/link", scratch.path());
    std::os::unix::fs::symlink(&real, &link).expect("a link");
    assert_eq!(real_path(&format!("{link}/a/b")), None);
    assert_eq!(canonical(&format!("{link}/a/b")), format!("{real}/a/b"));
}

#[test]
fn an_empty_variable_counts_as_unset() {
    let env = vec![("GLANCE_HOME".to_owned(), String::new())];
    let machine = Machine::new("/nowhere/home".into(), "/".into(), None, env, 0);
    assert_eq!(machine.var("GLANCE_HOME"), None);
    assert!(machine.glance_home.ends_with(".glance"));
}

#[cfg(unix)]
#[test]
fn a_real_path_keeps_the_names_that_are_not_links_as_written() {
    let scratch = crate::tests::Scratch::new();
    let root = scratch.path();
    std::fs::create_dir_all(format!("{root}/Real/a")).expect("a directory");
    for (target, link) in [
        ("../Real", "Real/up"),
        ("up/a/..", "Real/b"),
        ("c", "Real/c"),
    ] {
        std::os::unix::fs::symlink(target, format!("{root}/{link}")).expect("a link");
    }
    let found = |path: &str| real_path(&format!("{root}/{path}"));
    assert_eq!(found("Real/b/b/up/a"), Some(format!("{root}/Real/a")));
    assert_eq!(found("Real/c"), None);
    // Where the file system ignores case, the answer has the case of the question.
    if std::path::Path::new(&format!("{root}/REAL")).exists() {
        assert_eq!(found("REAL/a"), Some(format!("{root}/REAL/a")));
    }
}

#[test]
fn a_relative_state_directory_counts_from_the_process_directory() {
    let scratch = crate::tests::Scratch::new();
    let env = vec![("GLANCE_HOME".to_owned(), "state".to_owned())];
    let machine = Machine::new("/".into(), scratch.path().into(), None, env, 0);
    assert_eq!(machine.glance_home, resolve(scratch.path(), "state"));
}

#[test]
fn only_the_part_of_a_path_that_exists_is_looked_for() {
    let scratch = crate::tests::Scratch::new();
    let root = scratch.path();
    assert_eq!(existing(&format!("{root}/a/b")), Path::new(root));
    assert_eq!(existing(root), Path::new(root));
    assert_eq!(existing("no-such-directory/a"), Path::new(""));
    assert_eq!(
        existing(&format!("{root}/{}", "a/".repeat(200_000))),
        Path::new(root)
    );
}

#[test]
fn a_step_never_waits_past_the_time_the_hook_keeps_to_answer() {
    let mut machine = Machine::new("/h".into(), "/".into(), None, Vec::new(), 0);
    let hour = Duration::from_secs(3600);
    let before = Instant::now();
    assert!(machine.until(hour) >= before + hour, "no hook, no deadline");
    let soon = before + Duration::from_secs(1);
    machine.answer_by = Some(soon);
    assert_eq!(machine.until(hour), soon);
    machine.answer_by = Some(before);
    assert_eq!(machine.until(hour), before, "already past it");
}
