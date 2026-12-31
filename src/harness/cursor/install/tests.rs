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
    let machine = Machine::new(path("home"), path(""), Some(binary.clone()), Vec::new(), 1);
    let install = || install_from(&machine, Path::new("/nowhere"), false).expect("installed");
    assert!(install().is_none(), "no Cursor here");
    assert!(status(&machine).is_none());

    let file = path("home/.cursor/hooks.json");
    fs::create_dir_all(path("home/.cursor")).expect("a directory");
    let other = r#"{"version":1,"hooks":{"preToolUse":[{"command":"lint"}]}}"#;
    fs::write(&file, other).expect("a file");
    let installed = install().expect("Cursor is here");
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
    assert!(
        install_from(&machine, Path::new("/nowhere"), true)
            .expect("managed")
            .is_none()
    );

    let uninstalled = uninstall(&machine, false)
        .expect("uninstalled")
        .expect("Cursor");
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
