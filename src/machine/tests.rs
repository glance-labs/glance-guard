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
    assert_eq!(
        with_links_resolved(&format!("{link}/a/b")),
        format!("{real}/a/b")
    );
}

#[test]
fn an_empty_variable_counts_as_unset() {
    let env = vec![("AI_API_KEY".to_owned(), String::new())];
    let machine = Machine::new("/nowhere/home".into(), "/".into(), None, env, 0);
    assert_eq!(machine.var("AI_API_KEY"), None);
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

/// A repository's settings can set any variable but `HOME`, so none moves the state.
/// Only the owner's `--state-dir` does.
#[test]
fn the_state_directory_moves_for_the_owners_flag_and_no_variable() {
    let scratch = crate::tests::Scratch::new();
    let home = resolve(scratch.path(), "home");
    let env = vec![("GLANCE_HOME".to_owned(), "state".to_owned())];
    let machine = Machine::new(home.clone(), scratch.path().into(), None, env, 0);
    assert_eq!(machine.glance_home, resolve(&home, ".glance"));
    assert_eq!(machine.given_state_dir(), None);

    let moved = machine.with_state_dir("a/../test-state", StateDirFrom::Flag);
    let dir = resolve(scratch.path(), "test-state");
    assert_eq!(moved.glance_home, dir);
    assert_eq!(moved.given_state_dir(), Some(dir.as_str()));
    let absolute = resolve(scratch.path(), "elsewhere");
    let moved = moved.with_state_dir(&absolute, StateDirFrom::Hook);
    assert_eq!(moved.glance_home, absolute);
    assert_eq!(moved.state_dir_from, Some(StateDirFrom::Hook));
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

#[test]
fn the_home_before_sudo_is_that_of_who_typed_it() {
    let passwd = "root:x:0:0:root:/root:/bin/sh\nann:x:1000:0:Ann,,,:/home/ann:/bin/sh\n";
    assert_eq!(home_in_passwd(passwd, "1000").as_deref(), Some("/home/ann"));
    assert_eq!(home_in_passwd(passwd, "7"), None);

    let home_with = |env: &[(&str, &str)]| {
        let env = env.iter().map(|(k, v)| (k.to_string(), v.to_string()));
        let root = Machine::new("/root".to_owned(), String::new(), None, env.collect(), 0);
        root.before_sudo().home
    };
    assert_eq!(home_with(&[("SUDO_HOME", "/home/ann")]), "/home/ann");
    assert_eq!(home_with(&[]), "/root");
}
