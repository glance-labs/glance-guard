use super::*;
use crate::tests::Scratch;
use std::fs;

#[test]
fn install_writes_a_hook_for_each_event_and_uninstall_leaves_the_rest() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let binary = path("bin/glance-guard");
    fs::create_dir_all(path("bin")).expect("a directory");
    fs::write(&binary, "").expect("a file");
    let mut machine = Machine::new(path("home"), path(""), Some(binary.clone()), Vec::new(), 1);
    machine.temp_dir = "/nowhere".to_owned();
    let install = || install(&machine, false).expect("installed");
    assert!(status(&machine).is_none(), "no Cursor here");

    let file = path("home/.cursor/hooks.json");
    fs::create_dir_all(path("home/.cursor")).expect("a directory");
    let other = r#"{"version":1,"hooks":{"preToolUse":[{"command":"lint"}]}}"#;
    fs::write(&file, other).expect("a file");
    let installed = install();
    assert_eq!(installed.settings, file);
    assert!(installed.backup.is_some());
    install();
    let written: Value = serde_json::from_slice(&fs::read(&file).expect("the file")).expect("JSON");
    let ours = json!({ "command": command(&binary, None), "timeout": HARNESS_HOOK_TIMEOUT_S });
    assert_eq!(
        written["hooks"]["preToolUse"],
        json!([{ "command": "lint" }, ours])
    );
    for event in ["beforeShellExecution", "beforeMCPExecution"] {
        assert_eq!(written["hooks"][event], json!([ours]), "{event}");
    }
    let now = status(&machine).expect("a status");
    assert_eq!(now.hook, Some((for_shell(&binary), Binary::This)));
    assert!(now.is_running());

    let uninstalled = uninstall(&machine, false).expect("uninstalled");
    assert_eq!(uninstalled.removed, 3);
    let after: Value = serde_json::from_slice(&fs::read(&file).expect("the file")).expect("JSON");
    let empty = json!({ "version": 1, "hooks": {
        "preToolUse": [{ "command": "lint" }], "beforeShellExecution": [], "beforeMCPExecution": [],
    }});
    assert_eq!(after, empty);

    fs::write(&file, "{").expect("a file");
    let now = status(&machine).expect("a status");
    assert!(now.unreadable && now.hook.is_none());
}

#[test]
fn a_hooks_file_is_read_as_cursor_reads_it_and_keeps_its_comments() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let binary = path("bin/glance-guard");
    fs::create_dir_all(path("bin")).expect("a directory");
    fs::create_dir_all(path("home/.cursor")).expect("a directory");
    fs::write(&binary, "").expect("a file");
    let mut machine = Machine::new(path("home"), path(""), Some(binary.clone()), Vec::new(), 1);
    machine.temp_dir = "/nowhere".to_owned();
    let file = path("home/.cursor/hooks.json");
    let refused = |result: Result<(), String>, why: &str| {
        let before = fs::read(&file).expect("the file");
        let error = result.expect_err("refused");
        assert!(error.contains(why), "{error}");
        assert_eq!(fs::read(&file).expect("the file"), before);
    };

    install(&machine, false).expect("installed");
    let hooks = fs::read_to_string(&file).expect("the file");
    fs::write(&file, format!("// mine\n/* and\nthis */ {hooks}")).expect("a file");
    assert!(status(&machine).expect("a status").is_running());
    assert_eq!(installed_hooks(&machine).len(), 3);
    install(&machine, false).expect("installed");
    assert_eq!(installed_hooks(&machine).len(), 3);
    assert_eq!(uninstall(&machine, false).expect("uninstalled").removed, 3);
    let left = fs::read_to_string(&file).expect("the file");
    assert!(left.starts_with("// mine\n/* and\nthis */ {"), "{left}");

    // With no guard hook there is nothing to write.
    fs::write(&file, "{} // mine").expect("a file");
    assert_eq!(
        uninstall(&machine, false).expect("nothing to do").removed,
        0
    );

    // Cursor cuts a string at `//`, so it reads none of this file.
    let url = r#"{"version":1,"hooks":{"stop":[{"command":"curl https://a.test"}]}}"#;
    fs::write(&file, url).expect("a file");
    assert!(status(&machine).expect("a status").unreadable);
    refused(install(&machine, false).map(drop), "even inside quotes");
    fs::write(&file, format!("/* https://a.test */ {hooks}")).expect("a file");
    refused(
        uninstall(&machine, false).map(drop),
        "inside another comment",
    );

    // A glob can hold a whole comment, and the file is still JSON to both.
    let glob = r#"{"version":1,"hooks":{"stop":[{"command":"lint src/**/*.ts"}]}}"#;
    fs::write(&file, glob).expect("a file");
    install(&machine, false).expect("installed");
    let written = fs::read_to_string(&file).expect("the file");
    assert!(written.contains("lint src/**/*.ts"), "{written}");
}

#[test]
fn a_managed_install_keeps_an_administrators_hooks_and_counts_before_the_users() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let binary = path("bin/glance-guard");
    fs::create_dir_all(path("bin")).expect("a directory");
    fs::create_dir_all(path("home/.cursor")).expect("a directory");
    fs::write(&binary, "").expect("a file");
    let mut machine = Machine::new(path("home"), path(""), Some(binary), Vec::new(), 1);
    machine.temp_dir = "/nowhere".to_owned();
    let managed = path("managed");
    let file = path("managed/hooks.json");
    let status = || status_in(&machine, &managed).expect("a status");

    let installed = install_in(&machine, Some(&managed)).expect("installed");
    assert_eq!((&installed.settings, installed.backup), (&file, None));
    // Under `sudo` these would be root's, or in root's home.
    assert!(!Path::new(&path("home/.cursor/hooks.json")).exists());
    assert!(!Path::new(&path("home/.glance")).exists());
    let now = status();
    assert!(now.managed && now.is_running() && now.duplicate_in.is_none());
    assert_eq!(now.file, file);

    let admin_hooks = r#"{"version":1,"hooks":{"preToolUse":[{"command":"lint"}]}}"#;
    fs::write(&file, admin_hooks).expect("a file");
    let installed = install_in(&machine, Some(&managed)).expect("installed");
    assert!(installed.backup.is_some());
    // The user's hook runs as well, as Cursor drops no copy between these two files.
    install(&machine, false).expect("installed");
    let user_file = path("home/.cursor/hooks.json");
    assert_eq!(status().duplicate_in.as_ref(), Some(&user_file));

    let uninstalled = uninstall_from(&machine, Some(&managed)).expect("uninstalled");
    assert_eq!(uninstalled.removed, 3);
    let left: Value = serde_json::from_slice(&fs::read(&file).expect("the file")).expect("JSON");
    assert_eq!(left["hooks"]["preToolUse"], json!([{ "command": "lint" }]));
    let now = status();
    assert!(!now.managed && now.is_running());
    assert_eq!(now.file, user_file);
}

#[test]
#[cfg(not(windows))]
fn the_command_is_the_one_cursor_makes_of_claude_codes_hook_so_the_guard_runs_once() {
    // Cursor 3.36.4 quotes Claude Code's `command` and `args` so, and drops that
    // hook when its own hooks file holds the same command.
    let cases = [
        (
            "/usr/local/bin/glance-guard",
            None,
            "/usr/local/bin/glance-guard hook",
        ),
        (
            "/opt/my tools/glance-guard",
            Some("/s"),
            "'/opt/my tools/glance-guard' hook --state-dir /s",
        ),
        (
            "/opt/o'brien/glance-guard",
            None,
            "\"/opt/o'brien/glance-guard\" hook",
        ),
        (
            "/opt/o'b$x/glance-guard",
            None,
            r"'/opt/o'\''b$x/glance-guard' hook",
        ),
    ];
    for (program, state_dir, want) in cases {
        assert_eq!(command(program, state_dir), want);
        // The guard knows its own hook again, to replace or remove it.
        let hook = json!({ "command": want });
        assert_eq!(
            registered_program(&hook, program).map(|found| found.0),
            Some(program.to_owned())
        );
    }
}

#[test]
#[cfg(windows)]
fn on_windows_the_command_is_cursors_too() {
    // Cursor quotes Claude Code's hook as on any system, and adds PowerShell's `&`.
    let cases = [
        (
            "C:/bin/glance-guard.exe",
            Some(r"C:\s"),
            r"C:/bin/glance-guard.exe hook --state-dir 'C:\s'",
        ),
        (
            "C:/my bin/glance-guard.exe",
            None,
            "'C:/my bin/glance-guard.exe' hook",
        ),
        (
            "C:/o'brien/glance-guard.exe",
            Some(r"C:\o'brien\s"),
            r#""C:/o'brien/glance-guard.exe" hook --state-dir "C:\o'brien\s""#,
        ),
    ];
    for (program, state_dir, want) in cases {
        assert_eq!(command(program, state_dir), want);
        // The guard reads its own hook back as it wrote it.
        let hook = json!({ "command": want });
        let args: Vec<String> = state_dir
            .iter()
            .flat_map(|dir| ["--state-dir", dir])
            .map(String::from)
            .collect();
        assert_eq!(
            registered_program(&hook, program),
            Some((program.to_owned(), args))
        );
    }
}
