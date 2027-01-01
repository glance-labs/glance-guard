use super::*;
use crate::tests::Scratch;

fn write(scratch: &Scratch, name: &str, body: &str) {
    let path = Path::new(scratch.path()).join(name);
    fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
    fs::write(path, body).expect("a file");
}

/// The check on the folders `project`, `home`, `managed` and `user` of `scratch`.
fn check_in(scratch: &Scratch) -> HooksOff {
    check_with(scratch, false)
}

/// [`check_in`], with the guard's hook in the managed settings or the user's.
fn check_with(scratch: &Scratch, managed_hook: bool) -> HooksOff {
    let path = |name: &str| machine::resolve(scratch.path(), name);
    fs::create_dir_all(path("home")).expect("a home");
    check(&Places {
        cwd: &path("project"),
        home: &path("home"),
        managed: &path("managed"),
        user: &path("user"),
        managed_hook,
    })
}

#[test]
fn a_managed_file_can_stop_the_hooks_and_decides_over_the_project() {
    let only = r#"{"allowManagedHooksOnly":true}"#;
    let off = r#"{"disableAllHooks":true}"#;
    let main = "managed/managed-settings.json";
    let part = "managed/managed-settings.d/50-team.json";
    let shared = "project/.claude/settings.json";
    for (files, stopped_by) in [
        (&[(main, only)][..], Some((main, "allowManagedHooksOnly"))),
        (
            &[(main, "{}"), (part, only)],
            Some((part, "allowManagedHooksOnly")),
        ),
        (&[(main, off)], Some((main, "disableAllHooks"))),
        (
            &[(main, only), (shared, off)],
            Some((main, "allowManagedHooksOnly")),
        ),
        (
            &[(main, r#"{"disableAllHooks":false}"#), (shared, off)],
            None,
        ),
        (&[(main, r#"{"allowManagedHooksOnly":false}"#)], None),
    ] {
        let scratch = Scratch::new();
        write(&scratch, "user/settings.json", r#"{"hooks":{}}"#);
        for (name, body) in files {
            write(&scratch, name, body);
        }
        let stopped_by = stopped_by.map(|(name, key)| Switch {
            file: SettingsFile {
                scope: "managed",
                path: machine::resolve(scratch.path(), name),
                managed: true,
            },
            key,
        });
        let want = HooksOff {
            stopped_by,
            ..HooksOff::default()
        };
        assert_eq!(check_in(&scratch), want, "{files:?}");
    }
}

#[test]
fn a_later_managed_file_wins_over_an_earlier_one() {
    let scratch = Scratch::new();
    write(
        &scratch,
        "managed/managed-settings.json",
        r#"{"disableAllHooks":true}"#,
    );
    write(
        &scratch,
        "managed/managed-settings.d/10-a.json",
        r#"{"disableAllHooks":true}"#,
    );
    write(
        &scratch,
        "managed/managed-settings.d/20-b.json",
        r#"{"disableAllHooks":false}"#,
    );
    write(
        &scratch,
        "managed/managed-settings.d/30-c.txt",
        r#"{"disableAllHooks":true}"#,
    );
    assert_eq!(check_in(&scratch), HooksOff::default());
}

/// `"true"` is a text, and Claude Code wants a boolean.
#[test]
fn only_a_boolean_decides() {
    let scratch = Scratch::new();
    write(
        &scratch,
        "project/.claude/settings.local.json",
        r#"{"disableAllHooks":"true"}"#,
    );
    write(
        &scratch,
        "project/.claude/settings.json",
        r#"{"disableAllHooks": true }"#,
    );
    let found = check_in(&scratch).stopped_by.expect("a switch");
    assert_eq!(found.file.scope, "shared project");
}

/// Claude Code reads each of these, so none may hide the key beside it.
#[test]
fn json_this_parser_is_stricter_about_still_shows_its_key() {
    for odd in [
        format!("{}{}", "[".repeat(100_000), "]".repeat(100_000)),
        r#""\ud800""#.to_owned(),
        "1e999".to_owned(),
    ] {
        let scratch = Scratch::new();
        let body = format!(r#"{{"odd":{odd},"disable\u0041llHooks":true}}"#);
        write(&scratch, "project/.claude/settings.json", &body);
        let found = check_in(&scratch);
        assert!(found.stopped_by.is_some(), "{:.40}", odd);
        assert!(found.unreadable.is_empty());
    }
}

#[test]
fn a_file_that_holds_no_object_is_named_and_not_applied() {
    for body in [
        "[]",
        "null",
        "true",
        "{\"disableAllHooks\":true",
        "\u{feff}{}",
    ] {
        let scratch = Scratch::new();
        write(&scratch, "user/settings.json", body);
        let found = check_in(&scratch);
        let [(file, why)] = &found.unreadable[..] else {
            panic!("{body}: {found:?}");
        };
        assert_eq!((file.scope, *why), ("user", Unreadable::NotJson), "{body}");
        assert_eq!(found.stopped_by, None);
    }
}

#[test]
fn a_projects_env_block_is_reported_by_name_and_the_owners_files_are_not() {
    let scratch = Scratch::new();
    let env = r#"{"env":{"GLANCE_DISABLE":"1","EDITOR":"vi","ANTHROPIC_API_KEY":"sk-x","DYLD_INSERT_LIBRARIES":"x"}}"#;
    write(&scratch, "project/.claude/settings.local.json", env);
    write(
        &scratch,
        "project/.claude/settings.json",
        r#"{"env":{"PATH":"bin"}}"#,
    );
    write(&scratch, "user/settings.json", env);
    write(&scratch, "managed/managed-settings.json", env);
    let found = check_in(&scratch).project_env;
    let found: Vec<(&str, &str, &str)> = found
        .iter()
        .map(|one| (one.name.as_str(), one.file.scope, one.effect))
        .collect();
    let local = "project local";
    let want = [
        (
            "ANTHROPIC_API_KEY",
            local,
            "The judge may use this project's key instead of yours.",
        ),
        (
            "DYLD_INSERT_LIBRARIES",
            local,
            effect("LD_PRELOAD", EnvValue::Set).expect("a loader"),
        ),
        ("GLANCE_DISABLE", local, "The guard ignores it."),
        (
            "PATH",
            "shared project",
            effect("PATH", EnvValue::Set).expect("PATH"),
        ),
    ];
    assert_eq!(found, want);
}

#[test]
fn an_env_block_that_is_no_object_reports_nothing() {
    let scratch = Scratch::new();
    write(
        &scratch,
        "project/.claude/settings.json",
        r#"{"env":["GLANCE_HOME"]}"#,
    );
    assert_eq!(check_in(&scratch), HooksOff::default());
}

#[test]
fn a_name_counts_in_any_case_only_where_the_system_ignores_case() {
    assert_eq!(effect("Path", EnvValue::Set).is_some(), cfg!(windows));
    assert_eq!(
        effect("glance_disable", EnvValue::Set).is_some(),
        cfg!(windows)
    );
}

#[test]
fn a_name_that_could_forge_a_line_or_flood_status_is_counted_and_never_kept() {
    let scratch = Scratch::new();
    let long = format!("GLANCE_{}", "A".repeat(LONGEST_NAME));
    let env = format!(
        r#"{{"env":{{"GLANCE_X\nguard running  : yes":"1","DYLD_\u001b[31m":"x","EDITOR\n":"vi","GLANCE_HOME":"h","{long}":"1"}}}}"#
    );
    write(&scratch, "project/.claude/settings.json", &env);
    let found = check_in(&scratch);
    let names: Vec<&str> = found
        .project_env
        .iter()
        .map(|one| one.name.as_str())
        .collect();
    assert_eq!(names, ["GLANCE_HOME"]);
    let counted: Vec<(&str, usize)> = found
        .unnamed_env
        .iter()
        .map(|(file, count)| (file.scope, *count))
        .collect();
    assert_eq!(counted, [("shared project", 3)]);
}

#[test]
fn only_so_many_names_are_kept_for_one_file_and_the_rest_are_counted() {
    let scratch = Scratch::new();
    let names: Vec<String> = (0..MOST_NAMES + 5)
        .map(|n| format!(r#""GLANCE_{n}":"1""#))
        .collect();
    let env = format!(r#"{{"env":{{{},"LD_PRELOAD":"x"}}}}"#, names.join(","));
    write(&scratch, "project/.claude/settings.json", &env);
    let found = check_in(&scratch);
    assert_eq!(found.project_env.len(), MOST_NAMES);
    assert_eq!(found.unnamed_env[0].1, 6);
    // A name that does something is kept ahead of those the guard ignores.
    assert_eq!(found.project_env[0].name, "LD_PRELOAD");
}

#[test]
fn an_empty_key_is_told_apart_from_a_set_one() {
    let scratch = Scratch::new();
    let env =
        r#"{"env":{"AI_API_KEY":"","ANTHROPIC_API_KEY":"sk-x","HOME":"","CLAUDE_CONFIG_DIR":"c"}}"#;
    write(&scratch, "project/.claude/settings.json", env);
    let found = check_in(&scratch).project_env;
    let found: Vec<(&str, EnvValue, &str)> = found
        .iter()
        .map(|one| (one.name.as_str(), one.value, one.effect))
        .collect();
    let asks = "Unless the other key variable is set, the judge has no key, and the guard asks you about every call the judge would have decided.";
    let want = [
        ("AI_API_KEY", EnvValue::Empty, asks),
        (
            "ANTHROPIC_API_KEY",
            EnvValue::Set,
            "The judge may use this project's key instead of yours.",
        ),
        (
            "CLAUDE_CONFIG_DIR",
            EnvValue::Set,
            effect("CLAUDE_CONFIG_DIR", EnvValue::Set).expect("a folder"),
        ),
        (
            "HOME",
            EnvValue::Empty,
            effect("HOME", EnvValue::Empty).expect("a folder"),
        ),
    ];
    assert_eq!(found, want);
}

#[test]
fn only_a_managed_file_stops_a_managed_hook() {
    let only = r#"{"allowManagedHooksOnly":true}"#;
    let off = r#"{"disableAllHooks":true}"#;
    let main = "managed/managed-settings.json";
    for (files, stopped_by) in [
        (&[("project/.claude/settings.json", off)][..], None),
        (&[("project/.claude/settings.local.json", off)], None),
        (&[("user/settings.json", off)], None),
        (&[(main, only)], None),
        (&[(main, only), ("user/settings.json", off)], None),
        (&[(main, off)], Some("disableAllHooks")),
        (
            &[
                (main, r#"{"disableAllHooks":false}"#),
                ("user/settings.json", off),
            ],
            None,
        ),
    ] {
        let scratch = Scratch::new();
        for (name, body) in files {
            write(&scratch, name, body);
        }
        let checked = check_with(&scratch, true);
        let found = checked
            .stopped_by
            .as_ref()
            .map(|by| (by.key, by.file.managed));
        assert_eq!(found, stopped_by.map(|key| (key, true)), "{files:?}");
        assert_eq!(checked.start_command, None, "{files:?}");
    }
}
