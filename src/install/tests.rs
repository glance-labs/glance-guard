use super::*;
use crate::machine::StateDirFrom;
use crate::tests::Scratch;

/// A machine whose home, settings and binary are in `scratch`.
fn machine(scratch: &Scratch) -> Machine {
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let binary = path("bin/glance-guard");
    fs::create_dir_all(path("bin")).expect("a directory");
    fs::write(&binary, "").expect("a file");
    let env = vec![("CLAUDE_CONFIG_DIR".to_owned(), path("claude"))];
    Machine::new(path("home"), path(""), Some(binary), env, 1_700_000_123_456)
}

/// `install`, with the checks on where the binary is left to their own tests.
fn registers(settings: &str, program: &str) -> Result<String, String> {
    let mut settings: Map<String, Value> = serde_json::from_str(settings).expect("JSON");
    let entries = pre_tool_use(&mut settings, "the file")?;
    remove_ours(entries, program);
    Ok(Value::Object(settings).to_string())
}

fn settings(machine: &Machine, body: impl AsRef<[u8]>) -> String {
    let file = settings_file(machine);
    fs::create_dir_all(Path::new(&file).parent().expect("a folder")).expect("a directory");
    fs::write(&file, body).expect("a file");
    file
}

fn names_in(machine: &Machine) -> Vec<String> {
    let dir = surface::claude_config_dir(machine);
    let names = fs::read_dir(dir).expect("a folder").map(|entry| {
        let name = entry.expect("an entry").file_name();
        name.to_string_lossy().into_owned()
    });
    let mut names: Vec<String> = names.collect();
    names.sort();
    names
}

#[test]
fn only_a_copy_in_the_temporary_directory_is_short_lived_by_its_path() {
    let place = |dir| short_lived_place(dir, Path::new("/tmp/w"));
    assert_eq!(
        place("/tmp/w/pkg/dist/guard"),
        Some("a temporary directory")
    );
    for dir in [
        // In a cache folder of npm, which no binary of the guard runs from.
        "/Users/x/.npm/_npx/9a1/node_modules/glance-guard/dist/guard",
        "/usr/local/lib/node_modules/glance-guard/dist/guard",
        "/opt/homebrew/lib/node_modules/glance-guard/dist/guard",
        "/Users/x/dev/glance-guard/dist/guard",
    ] {
        assert_eq!(place(dir), None, "{dir}");
    }
}

#[test]
fn a_build_folder_is_known_by_the_mark_cargo_leaves_in_it() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    fs::create_dir_all(path("out/release")).expect("a directory");
    let program = path("out/release/glance-guard");
    let elsewhere = path("tmp");
    let place = || short_lived_place(&program, Path::new(&elsewhere));
    assert_eq!(place(), None);
    fs::write(path("out/CACHEDIR.TAG"), "").expect("a file");
    assert_eq!(place(), Some("a build or cache folder"));
}

/// The command to run once the binary is somewhere durable is the one the owner typed.
#[test]
fn a_refusal_gives_back_the_owners_state_dir() {
    let scratch = Scratch::new();
    let machine = machine(&scratch).with_state_dir("my state", StateDirFrom::Flag);
    let refused = durable_program(&machine, Path::new(scratch.path())).expect_err("refused");
    let dir = quote(&machine::resolve(scratch.path(), "my state"));
    let again = format!("\n  glance-guard guard install --state-dir {dir}\n");
    assert!(refused.contains(&again), "{refused}");
}

#[cfg(unix)]
#[test]
fn a_temporary_directory_is_known_by_either_spelling() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    fs::create_dir_all(path("real")).expect("a directory");
    std::os::unix::fs::symlink(path("real"), path("temp")).expect("a link");
    fs::write(path("real/glance-guard"), "").expect("a file");
    for program in [path("real/glance-guard"), path("temp/glance-guard")] {
        for temp in [path("real"), path("temp")] {
            let place = short_lived_place(&program, Path::new(&temp));
            assert_eq!(place, Some("a temporary directory"), "{program} {temp}");
        }
    }
    assert_eq!(
        short_lived_place(&path("realm/x"), Path::new(&path("real"))),
        None
    );
}

#[test]
fn a_binary_that_cannot_be_found_is_not_registered() {
    let scratch = Scratch::new();
    let mut machine = machine(&scratch);
    for executable in [None, Some(machine::resolve(scratch.path(), "gone"))] {
        machine.executable = executable;
        let refused = durable_program(&machine, Path::new("/nowhere"));
        assert!(refused.is_err_and(|why| why.starts_with("Refusing to install: cannot tell")));
    }
}

#[test]
fn a_hook_comes_back_as_the_program_and_the_arguments_it_names() {
    let state = ["--state-dir", "/tmp/my $state"]
        .map(str::to_owned)
        .to_vec();
    for program in [
        "/usr/local/bin/glance-guard",
        "/Users/jane doe/bin/glance-guard",
        "/a \"b\" $HOME `c` it's \\ é/glance-guard",
        "/opt/renamed guard",
        "/opt/renamed",
    ] {
        let found = |hook: Value| registered_program(&hook, program);
        let plain = (for_shell(program), Vec::new());
        assert_eq!(found(hook_entry(program, None)), Some(plain));
        let with_state = (for_shell(program), state.clone());
        let entry = hook_entry(program, Some("/tmp/my $state"));
        assert_eq!(found(entry), Some(with_state));
        // As an older install wrote it.
        let older = json!({ "command": format!("{} hook", quote(&for_shell(program))) });
        assert_eq!(found(older), Some((for_shell(program), Vec::new())));
        // A shell in `command`, with the guard in its script.
        let script = format!("{} hook", quote(&for_shell(program)));
        for shell in ["bash", "C:/Program Files/Git/bin/BASH.EXE", "pwsh"] {
            let wrapped = json!({ "command": shell, "args": ["-NoProfile", "-c", script] });
            assert_eq!(start(&wrapped), Start::Shell);
            assert_eq!(found(wrapped), Some((for_shell(program), Vec::new())));
        }
    }
    let plain = "/usr/local/bin/glance-guard";
    // No shell starts it, so an operator is an argument like any other.
    let hook = json!({ "command": plain, "args": ["hook", ">", "x"] });
    let found = registered_program(&hook, plain).map(|(_, arguments)| arguments);
    assert_eq!(found, Some(vec![">".to_owned(), "x".to_owned()]));
    for hook in [
        json!({ "command": plain, "args": [] }),
        json!({ "command": plain, "args": ["status"] }),
        json!({ "command": plain, "args": ["hook", 1] }),
        json!({ "command": "echo", "args": [plain, "hook"] }),
        // Claude Code looks for a program of this whole name.
        json!({ "command": format!("{plain} hook"), "args": [] }),
    ] {
        assert_eq!(registered_program(&hook, plain), None, "{hook}");
    }
    // A redirect is the shell's, and the hook never sees it.
    let hook = json!({ "command": format!("{plain} hook --wat 2>/dev/null | cat") });
    let found = registered_program(&hook, plain).map(|(_, arguments)| arguments);
    assert_eq!(found, Some(vec!["--wat".to_owned()]));
    // The binary takes `--state-dir` before `hook` as well.
    let hook = json!({ "command": format!("{plain} --state-dir /s hook --wat") });
    let found = registered_program(&hook, plain).map(|(_, arguments)| arguments);
    let arguments = ["--state-dir", "/s", "--wat"].map(str::to_owned);
    assert_eq!(found, Some(arguments.to_vec()));
}

#[test]
fn only_the_guards_own_hook_is_taken_for_it() {
    for (command, ours) in [
        ("/x/glance-guard hook", true),
        ("glance-guard hook", true),
        (
            "GLANCE_TRACE=1 '/my apps/glance-guard' hook 2>/dev/null",
            true,
        ),
        ("/my\\ apps/glance-guard hook", true),
        ("\"C:/Program Files/glance-guard.exe\" hook", true),
        ("C:\\tools\\Glance-Guard.exe hook", true),
        ("/x/glance-guard --state-dir /s hook", true),
        ("/x/glance-guard --state-dir=/s hook", true),
        // The hook runs it and refuses the missing path, so it is the guard's.
        ("/x/glance-guard --state-dir hook", true),
        ("/x/glance-guard --state-dir hook --wat", false),
        ("/x/glance-guard --wat hook", false),
        ("/x/glance-guard status", false),
        ("/x/glance-guard", false),
        ("/x/my-glance-guard hook", false),
        ("/x/glance-guard-wrapper hook", false),
        ("/x/glance-guard/other hook", false),
        ("echo 'glance-guard hook'", false),
        ("", false),
    ] {
        let found = registered_program(&json!({ "command": command }), "/y/z");
        assert_eq!(found.is_some(), ours, "{command}");
    }
    for hook in [
        json!(null),
        json!([]),
        json!({ "command": 1 }),
        json!({ "type": "prompt" }),
    ] {
        assert_eq!(registered_program(&hook, ""), None, "{hook}");
    }
}

#[test]
fn every_key_and_hook_the_guard_did_not_write_stays_in_its_order() {
    let older = r#"{"type":"command","command":"/old/glance-guard hook","timeout":3}"#;
    let ours = r#"{"type":"command","command":"/old/glance-guard","args":["hook"]}"#;
    let before = format!(
        r#"{{"z":1,"hooks":{{"Stop":[],"PreToolUse":[{{"matcher":"Bash","hooks":[{{"command":"a"}},{older}]}},{{"hooks":[{ours}]}},7,{{"hooks":{{}}}},{{"hooks":[]}}],"A":null}},"a":{{"b":2.50}}}}"#
    );
    let after = r#"{"z":1,"hooks":{"Stop":[],"PreToolUse":[{"matcher":"Bash","hooks":[{"command":"a"}]},7,{"hooks":{}},{"hooks":[]}],"A":null},"a":{"b":2.5}}"#;
    assert_eq!(
        registers(&before, "/new/glance-guard").as_deref(),
        Ok(after)
    );
}

#[test]
fn a_list_is_made_only_where_there_is_none() {
    let made = Ok(r#"{"hooks":{"PreToolUse":[]}}"#.to_owned());
    for none in [
        "{}",
        r#"{"hooks":null}"#,
        r#"{"hooks":{"PreToolUse":null}}"#,
    ] {
        assert_eq!(registers(none, "/x"), made, "{none}");
    }
    for wrong in [
        r#"{"hooks":[]}"#,
        r#"{"hooks":"x"}"#,
        r#"{"hooks":{"PreToolUse":{}}}"#,
    ] {
        let refused = registers(wrong, "/x");
        assert!(
            refused.is_err_and(|why| why.ends_with("was not changed.")),
            "{wrong}"
        );
    }
}

#[test]
fn uninstall_leaves_a_file_it_cannot_parse_as_it_was() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let absent = uninstall(&machine, false).map(|done| done.removed);
    assert_eq!(absent, Ok(0));
    for broken in [
        &b"{\"hooks\": {"[..],
        b"[]",
        b"{\"a\":\"\xff\"}",
        b"// note\n{}",
    ] {
        let file = settings(&machine, broken);
        assert!(uninstall(&machine, false).is_err_and(|why| why.contains("was not changed")));
        assert_eq!(fs::read(&file).expect("the file"), broken);
        assert_eq!(names_in(&machine), ["settings.json"]);
    }
}

#[cfg(unix)]
#[test]
fn a_write_keeps_the_link_and_the_permissions_and_leaves_no_draft() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let file = settings(&machine, "{}");
    let real = machine::resolve(scratch.path(), "dotfiles.json");
    fs::rename(&file, &real).expect("a move");
    std::os::unix::fs::symlink(&real, &file).expect("a link");
    fs::set_permissions(&real, fs::Permissions::from_mode(0o640)).expect("permissions");
    write_whole(&file, Map::from_iter([("a".to_owned(), json!(1))])).expect("a write");
    assert_eq!(
        fs::read_to_string(&real).expect("the file"),
        "{\n  \"a\": 1\n}\n"
    );
    assert!(fs::symlink_metadata(&file).expect("the link").is_symlink());
    let mode = fs::metadata(&real).expect("the file").permissions().mode();
    assert_eq!(mode & 0o777, 0o640);
    assert_eq!(names_in(&machine), ["settings.json"]);

    fs::remove_file(&real).expect("a removal");
    assert!(
        read_settings(&file).is_err(),
        "a link to nothing is not a missing file"
    );
}

#[cfg(unix)]
#[test]
fn a_write_that_fails_leaves_the_old_file() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let file = settings(&machine, "{\"old\":1}");
    let allow = |path: &str, mode| {
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("permissions");
    };
    allow(&file, 0o400);
    assert!(write_whole(&file, Map::new()).is_err(), "a read-only file");
    allow(&file, 0o600);
    let dir = surface::claude_config_dir(&machine);
    allow(&dir, 0o500);
    assert!(
        write_whole(&file, Map::new()).is_err(),
        "a read-only folder"
    );
    allow(&dir, 0o700);
    assert_eq!(fs::read_to_string(&file).expect("the file"), "{\"old\":1}");
    assert_eq!(names_in(&machine), ["settings.json"]);
}

#[test]
fn status_says_which_program_the_hook_runs() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let this = this_program(&machine);
    let shell = |program: &str| format!("{} hook", quote(&for_shell(program)));
    let other = machine::resolve(scratch.path(), "bin/old/glance-guard");
    fs::create_dir_all(Path::new(&other).parent().expect("a folder")).expect("a directory");
    fs::write(&other, "").expect("a file");
    let gone = machine::resolve(scratch.path(), "gone/glance-guard");
    let entry = |program: &str| hook_entry(program, None);
    let command = |command: &str| json!({ "command": command });
    for (hook, want, running, in_shell) in [
        (entry(&this), Binary::This, true, false),
        (entry(&other), Binary::Other, true, false),
        (entry(&gone), Binary::Missing, false, false),
        (command(&shell(&this)), Binary::This, true, true),
        (
            json!({ "command": "bash", "args": ["-c", shell(&this)] }),
            Binary::This,
            true,
            true,
        ),
        (command("glance-guard hook"), Binary::Unknown, true, true),
        (entry("glance-guard"), Binary::Unknown, true, false),
        // Only a shell expands these.
        (entry("~/bin/glance-guard"), Binary::Missing, false, false),
        (
            entry("$HOME/bin/glance-guard"),
            Binary::Missing,
            false,
            false,
        ),
        (
            json!({ "command": "glance-guard hook", "args": null }),
            Binary::Unknown,
            true,
            true,
        ),
        (
            command("$TOOLS/glance-guard hook"),
            Binary::Unknown,
            true,
            true,
        ),
    ] {
        let written = json!({ "hooks": { "PreToolUse": [{ "hooks": [hook] }] } });
        settings(&machine, written.to_string());
        let status = status(&machine, scratch.path());
        let found = status.hook.as_ref().map(|(_, binary)| *binary);
        assert_eq!(
            (found, status.replace_with.is_some()),
            (Some(want), in_shell),
            "{hook}"
        );
        assert_eq!(
            status.is_running(),
            running || status.hooks_off.stopped_by.is_some()
        );
    }
    settings(&machine, "{}");
    let status = status(&machine, scratch.path());
    assert!(status.hook.is_none() && !status.is_running());
}

#[test]
fn install_and_uninstall_change_only_the_settings_claude_code_reads() {
    let other = r#"{"model":"x","hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"lint"}]}]}}"#;
    for config_dir in [true, false] {
        let scratch = Scratch::new();
        let path = |name: &str| machine::resolve(scratch.path(), name);
        let mut machine = machine(&scratch);
        let (mut used, mut unused) = (
            path("claude/settings.json"),
            path("home/.claude/settings.json"),
        );
        if !config_dir {
            machine.env.retain(|(name, _)| name != "CLAUDE_CONFIG_DIR");
            (used, unused) = (unused, used);
        }
        fs::create_dir_all(Path::new(&used).parent().expect("a folder")).expect("a directory");
        fs::write(&used, other).expect("a file");

        let installed = install_from(&machine, Path::new("/nowhere"), None).expect("installed");
        assert_eq!(
            installed.settings, used,
            "CLAUDE_CONFIG_DIR set: {config_dir}"
        );
        let backup = installed.backup.expect("a backup");
        assert_eq!(fs::read_to_string(backup).expect("the backup"), other);
        install_from(&machine, Path::new("/nowhere"), None).expect("installed again");

        let uninstalled = uninstall(&machine, false).expect("uninstalled");
        assert_eq!(
            (uninstalled.settings, uninstalled.removed),
            (used.clone(), 1)
        );
        // Back to the same text: install kept the rest, and twice wrote one entry of its own.
        let after: Value =
            serde_json::from_str(&fs::read_to_string(&used).expect("the file")).expect("JSON");
        assert_eq!(after.to_string(), other);
        assert!(!Path::new(&unused).exists(), "{unused}");
    }
}

#[test]
fn install_with_a_state_dir_gives_the_hook_that_dir() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let machine = machine(&scratch).with_state_dir("test-state", StateDirFrom::Flag);
    let installed = install_from(&machine, Path::new("/nowhere"), None).expect("installed");
    let settings = fs::read_to_string(&installed.settings).expect("the settings");
    let settings: Value = serde_json::from_str(&settings).expect("JSON");
    let hook = &settings["hooks"]["PreToolUse"][0]["hooks"][0];
    let [binary, state] = ["bin/glance-guard", "test-state"].map(path);
    assert_eq!(
        (&hook["command"], &hook["args"]),
        (
            &json!(for_shell(&binary)),
            &json!(["hook", "--state-dir", state])
        )
    );
    assert!(Path::new(&path("test-state")).is_dir());
    assert!(!Path::new(&path("home/.glance")).exists());
    assert_eq!(uninstall(&machine, false).expect("uninstalled").removed, 1);
}

#[test]
fn a_managed_install_writes_only_the_guards_own_file_and_uninstall_removes_it() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let machine = machine(&scratch);
    let user = settings(&machine, "{}");
    let managed = path("managed");
    let file = path("managed/managed-settings.d/glance-guard.json");

    let installed =
        install_from(&machine, Path::new("/nowhere"), Some(&managed)).expect("installed");
    assert_eq!(
        (installed.settings.as_str(), installed.backup),
        (&*file, None)
    );
    let written: Value =
        serde_json::from_str(&fs::read_to_string(&file).expect("the file")).expect("JSON");
    let want = json!({ "hooks": { "PreToolUse": [{
        "matcher": "*",
        "hooks": [{
            "type": "command", "command": for_shell(&this_program(&machine)), "args": ["hook"],
            "timeout": HOST_HOOK_TIMEOUT_S,
        }],
    }] } });
    assert_eq!(written, want);
    // Claude Code runs as the owner, who must be able to read what root wrote.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &str| fs::metadata(path).expect("it").permissions().mode() & 0o777;
        let dirs = [&managed, &path("managed/managed-settings.d")];
        assert_eq!(
            (mode(&file), dirs.map(|dir| mode(dir))),
            (0o644, [0o755; 2])
        );
    }
    // Under `sudo` these would be root's, or in root's home.
    assert_eq!(fs::read_to_string(&user).expect("the file"), "{}");
    assert!(!Path::new(&path("home/.glance")).exists());

    install_from(&machine, Path::new("/nowhere"), Some(&managed)).expect("installed again");
    assert_eq!(installed_hooks_in(&machine, &managed).len(), 1);
    let removed = |()| {
        uninstall_managed(&machine, &file)
            .expect("uninstalled")
            .removed
    };
    assert_eq!([removed(()), removed(())], [1, 0]);
    assert!(!Path::new(&file).exists());
}

#[test]
fn a_managed_hook_counts_before_the_users_and_no_project_can_stop_it() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let typed = machine(&scratch).with_state_dir("typed", StateDirFrom::Flag);
    // The state directory an earlier hook gave is one user's, and stays out of the managed hook.
    let machine = machine(&scratch).with_state_dir("user-state", StateDirFrom::Hook);
    let managed = path("managed");
    let refused = install_from(&typed, Path::new("/nowhere"), Some(&managed));
    assert!(refused.is_err_and(|why| why.contains("--state-dir")));
    install_from(&machine, Path::new("/nowhere"), Some(&managed)).expect("installed");
    let user =
        json!({ "hooks": { "PreToolUse": [{ "hooks": [{ "command": "glance-guard hook" }] }] } });
    settings(&machine, user.to_string());
    let project = path("project/.claude");
    fs::create_dir_all(&project).expect("a directory");
    let off = r#"{"disableAllHooks":true}"#;
    fs::write(machine::resolve(&project, "settings.json"), off).expect("a file");

    let hooks = installed_hooks_in(&machine, &managed);
    assert_eq!(hooks[0].1, Vec::<String>::new());
    assert_eq!(hooks[1], ("glance-guard".to_owned(), Vec::new()));

    let status = status_in(&machine, &path("project"), &managed);
    assert!(status.managed && status.is_running());
    assert_eq!(
        status.settings,
        path("managed/managed-settings.d/glance-guard.json")
    );
    let binary = status.hook.as_ref().map(|(_, binary)| *binary);
    assert_eq!(binary, Some(Binary::This));

    // A plain install does not touch the managed file, so the command says which it is.
    let user = "glance-guard guard install";
    assert_eq!(status.replace_with, Some((Start::NoArgs, user)));
    let older =
        json!({ "hooks": { "PreToolUse": [{ "hooks": [{ "command": "glance-guard hook" }] }] } });
    let file = path("managed/managed-settings.d/glance-guard.json");
    fs::write(file, older.to_string()).expect("a file");
    let older = status_in(&machine, &path("project"), &managed);
    assert_eq!(
        older.replace_with,
        Some((Start::NoArgs, "glance-guard guard install --managed"))
    );

    // Without the managed hook, the same project does stop the user's.
    let status = status_in(&machine, &path("project"), &path("no-managed"));
    assert!(!status.managed && !status.is_running());
}
