//! The command line as its caller meets it: the real binary, its exit status,
//! and what lands on stdout.

use std::process::{Command, Output};

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_glance-guard"))
        .args(args)
        .output()
        .expect("the binary runs")
}

#[test]
fn version_is_the_crate_version() {
    let out = run(&["--version"]);
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout).trim(),
        env!("CARGO_PKG_VERSION")
    );
}

#[test]
fn an_unknown_argument_fails_without_blocking_the_harness() {
    let out = run(&["no-such-command"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

/// An older Claude Code drops the hook's arguments: block rather than run calls unchecked.
#[test]
fn no_arguments_with_piped_input_blocks_the_call() {
    use std::io::Write;
    use std::process::Stdio;
    let mut child = Command::new(env!("CARGO_BIN_EXE_glance-guard"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("the binary runs");
    let payload = br#"{"tool_name":"Bash","tool_input":{"command":"echo hi"}}"#;
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(payload)
        .expect("written");
    let out = child.wait_with_output().expect("the binary ends");
    assert_eq!(out.status.code(), Some(2));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("2.1.139"));
}

/// The owner's commands run for real, in a directory of their own.
#[cfg(unix)]
mod owner {
    use serde_json::Value;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Output, Stdio};

    const BINARY: &str = env!("CARGO_BIN_EXE_glance-guard");

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let temp = std::env::temp_dir().canonicalize().expect("a temp dir");
            let dir = temp.join(format!("glance-cli-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            // Claude Code is on the machine, so that a plain `guard install` takes it.
            for made in ["home/.claude", "project", "tmp"] {
                fs::create_dir_all(dir.join(made)).expect("a directory");
            }
            Self(dir)
        }

        fn path(&self, name: &str) -> String {
            self.0.join(name).to_string_lossy().into_owned()
        }

        /// A command that sees no setting, state or agent session but this directory's.
        fn command(&self, program: &str) -> Command {
            let mut command = Command::new(program);
            command
                .env_clear()
                .env("PATH", std::env::var_os("PATH").unwrap_or_default())
                .env("HOME", self.path("home"))
                .env("USERPROFILE", self.path("home"))
                .env("CLAUDE_CONFIG_DIR", self.path("home/.claude"))
                // So that a binary in this directory is not in the temporary one.
                .env("TMPDIR", self.path("tmp"))
                .current_dir(self.path("project"));
            command
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn text(value: &Value) -> &str {
        value.as_str().expect("a string")
    }

    fn stdout(out: &Output) -> String {
        String::from_utf8(out.stdout.clone()).expect("UTF-8")
    }

    fn stderr(out: &Output) -> String {
        String::from_utf8(out.stderr.clone()).expect("UTF-8")
    }

    /// The files on disk, where Claude Code starts, `CLAUDE_CONFIG_DIR` unless it is empty, and
    /// what `guard status` says after `claude-code running`. `{R}` is the scratch directory.
    type Started<'a> = (&'a [(&'a str, &'a str)], &'a str, &'a str, &'a str);

    const HOOKED: &str = "{HOOKED}";
    const HOOKED_OFF: &str = "{HOOKED_OFF}";
    const OFF: &str = r#"{"disableAllHooks": true}"#;
    const ON: &str = r#"{"disableAllHooks": false}"#;
    const USER: &str = "home/.claude/settings.json";
    const SHARED: &str = "project/.claude/settings.json";
    const LOCAL: &str = "project/.claude/settings.local.json";

    #[test]
    fn status_says_whether_the_hook_runs_and_which_file_stops_it() {
        let stopped = |file: &str, scope: &str| {
            let remedy = match scope {
                "user" => r#"--settings '{"disableAllHooks":false}'"#,
                _ => "--setting-sources user",
            };
            format!(
                "NO. Claude Code settings stop the hook in this directory.\n                 \
                 disableAllHooks is true in {{R}}/{file} ({scope} settings)\n                 \
                 To start Claude Code with the guard on, run: claude {remedy}"
            )
        };
        let not_installed = "NO. The hook is not installed. Run: glance-guard guard install";
        let shared = stopped(SHARED, "shared project");
        let local = stopped(LOCAL, "project local");
        let user = stopped(USER, "user");
        // The user's own file is off too, so leaving the project's out would not help.
        let both = shared.replace(
            "--setting-sources user",
            r#"--settings '{"disableAllHooks":false}'"#,
        );
        let managed_only = "yes\nnote               : allowManagedHooksOnly is true in \
            {R}/project/.claude/settings.json, but Claude Code applies it only in managed \
            settings, so it has no effect here.";
        let broken = "yes\nnote               : {R}/project/.claude/settings.json is not valid JSON. \
            Claude Code ignores a broken settings file, so it was not checked.";
        let unread = "yes\nnote               : {R}/project/.claude/settings.json could not be read, \
            so it was not checked.";
        let root_local = "repo/.claude/settings.local.json";
        let sub_local = "repo/sub/.claude/settings.local.json";
        let sub_shared = "repo/sub/.claude/settings.json";
        let older = stopped(sub_local, "project local, older location");
        let sub = stopped(sub_shared, "shared project");
        let root = stopped(root_local, "project local");
        let config = stopped("config/settings.json", "user");
        let env_set = "yes\nproject env        : GLANCE_DISABLE is set in \
            .claude/settings.json. The guard ignores it.";
        let cases: [Started; 27] = [
            (&[(USER, HOOKED), (SHARED, OFF)], "project", "", &shared),
            (&[(USER, HOOKED), (LOCAL, OFF)], "project", "", &local),
            (&[(USER, HOOKED_OFF)], "project", "", &user),
            (&[(USER, HOOKED_OFF), (SHARED, OFF)], "project", "", &both),
            (
                &[(USER, HOOKED), (SHARED, ON), (LOCAL, OFF)],
                "project",
                "",
                &local,
            ),
            (&[(USER, r#"{"hooks": {}}"#)], "project", "", not_installed),
            (&[(USER, HOOKED)], "project", "", "yes"),
            (
                &[(USER, HOOKED), (SHARED, r#"{"model": "x"}"#), (LOCAL, "{}")],
                "project",
                "",
                "yes",
            ),
            (&[(USER, HOOKED), (SHARED, ON)], "project", "", "yes"),
            (&[(USER, HOOKED), (LOCAL, ON)], "project", "", "yes"),
            (&[(USER, HOOKED_OFF), (SHARED, ON)], "project", "", "yes"),
            (
                &[(USER, HOOKED), (SHARED, OFF), (LOCAL, ON)],
                "project",
                "",
                "yes",
            ),
            (
                &[
                    (USER, HOOKED),
                    (SHARED, r#"{"allowManagedHooksOnly": true}"#),
                ],
                "project",
                "",
                managed_only,
            ),
            // A project with a `.claude` that holds no settings.
            (
                &[(USER, HOOKED), ("project/.claude/notes.md", "")],
                "project",
                "",
                "yes",
            ),
            (
                &[(USER, HOOKED), (SHARED, r#"{"disableAllHooks": true,"#)],
                "project",
                "",
                broken,
            ),
            (&[(USER, HOOKED), (SHARED, "")], "project", "", "yes"),
            // A directory where the file should be.
            (
                &[(USER, HOOKED), ("project/.claude/settings.json/x", "")],
                "project",
                "",
                unread,
            ),
            // Claude Code reads the local file at the repository's root, and the shared one
            // where it starts.
            (&[(USER, HOOKED), (root_local, OFF)], "repo/sub", "", &root),
            (&[(USER, HOOKED), (sub_local, OFF)], "repo/sub", "", &older),
            (
                &[(USER, HOOKED), (root_local, ON), (sub_local, OFF)],
                "repo/sub",
                "",
                "yes",
            ),
            (
                &[(USER, HOOKED), ("repo/.claude/settings.json", OFF)],
                "repo/sub",
                "",
                "yes",
            ),
            (&[(USER, HOOKED), (sub_shared, OFF)], "repo/sub", "", &sub),
            // A repository inside the project is a project of its own.
            (
                &[(USER, HOOKED), ("repo/.claude/settings.json", OFF)],
                "repo/inner",
                "",
                "yes",
            ),
            (
                &[
                    (USER, r#"{"hooks": {}}"#),
                    ("config/settings.json", HOOKED_OFF),
                ],
                "project",
                "config",
                &config,
            ),
            (
                &[(USER, r#"{"hooks": {}}"#), ("config/settings.json", HOOKED)],
                "project",
                "config",
                "yes",
            ),
            (&[(USER, HOOKED)], "project", "config", not_installed),
            // Only a guard-related variable is named, and never its value.
            (
                &[
                    (USER, HOOKED),
                    (
                        SHARED,
                        r#"{"env": {"GLANCE_DISABLE": "1", "EDITOR": "vi"}}"#,
                    ),
                ],
                "project",
                "",
                env_set,
            ),
        ];
        for (at, case) in cases.into_iter().enumerate() {
            status(at, case);
        }
    }

    /// Checks everything `guard status` prints but the lines about the build and the state.
    fn status(at: usize, (files, cwd, config, says): Started) {
        let scratch = Scratch::new(&format!("status-{at}"));
        let hooks = format!(
            r#""hooks": {{"PreToolUse": [{{"matcher": "*", "hooks": [
                {{"type": "command", "command": "{BINARY}", "args": ["hook"], "timeout": 15}}]}}]}}"#
        );
        for repository in ["repo", "repo/inner"] {
            let path = scratch.path(repository);
            let made = Command::new("git").args(["init", "-q", &path]).status();
            assert!(made.expect("git runs").success());
        }
        fs::create_dir_all(scratch.path("repo/sub")).expect("a directory");
        for (name, body) in files {
            let path = PathBuf::from(scratch.path(name));
            let body = match *body {
                HOOKED => format!("{{{hooks}}}"),
                HOOKED_OFF => format!(r#"{{{hooks}, "disableAllHooks": true}}"#),
                body => body.to_owned(),
            };
            fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
            fs::write(path, body).expect("a file");
        }
        let mut command = scratch.command(BINARY);
        command.args(["guard", "status"]);
        command.current_dir(scratch.path(cwd));
        let settings = match config {
            "" => {
                command.env_remove("CLAUDE_CONFIG_DIR");
                scratch.path(USER)
            }
            config => {
                command.env("CLAUDE_CONFIG_DIR", scratch.path(config));
                scratch.path(&format!("{config}/settings.json"))
            }
        };
        let out = command.output().expect("the binary runs");
        let installed = !says.contains("not installed");
        let runs = match installed {
            true => format!("{BINARY} (this binary)"),
            false => "nothing".to_owned(),
        };
        let root = scratch.path("");
        let want = format!(
            "state dir          : {}\n\
             hook time limit    : 8 s\nguard state        : active\n\
             claude-code file   : {settings}\nclaude-code runs   : {runs}\n\
             checked for        : {}\nclaude-code running: {}\n\
             not checked        : --settings on the claude command line, server-managed settings, an \
             MDM profile or registry policy",
            scratch.path("home/.glance"),
            scratch.path(cwd),
            says.replace("{R}", root.trim_end_matches('/'))
                .replace("\n                 ", "\n                     "),
        );
        let own = ["version", "this project", "policy build"];
        let got = stdout(&out);
        let kept = got.trim_end().lines();
        let kept = kept.filter(|line| !own.iter().any(|label| line.starts_with(label)));
        assert_eq!(kept.collect::<Vec<_>>().join("\n"), want, "case {at}");
        let status = if says.starts_with("yes") { 0 } else { 3 };
        assert_eq!(
            (out.status.code(), stderr(&out)),
            (Some(status), String::new())
        );
    }

    #[test]
    fn install_and_uninstall_refuse_inside_an_agent_session() {
        let scratch = Scratch::new("agent-session");
        let settings = scratch.path("home/.claude/settings.json");
        fs::create_dir_all(scratch.path("home/.claude")).expect("a directory");
        let hook = format!(
            r#"{{"hooks":{{"PreToolUse":[{{"matcher":"*","hooks":[{{"type":"command","command":"{BINARY} hook","timeout":3}}]}}]}}}}"#
        );
        fs::write(&settings, &hook).expect("the settings");
        for (verb, effect) in [
            ("uninstall", "switches the guard off"),
            (
                "install",
                "changes which guard code runs on every tool call",
            ),
        ] {
            let mut command = scratch.command(BINARY);
            command.env_remove("CLAUDE_CONFIG_DIR");
            command.envs([("CLAUDECODE", "1"), ("CLAUDE_TOOL_USE_ID", "t")]);
            let out = command.args(["guard", verb]).output().expect("it runs");
            let says = format!(
                "glance-guard guard {verb}: refusing to run inside an agent session.\n\n\
                 This command {effect}. Run it yourself from\n\
                 your own terminal, outside the agent, so the decision is a person's.\n\n\
                 If you are the owner and this is your own shell, unset CLAUDECODE first.\n"
            );
            assert_eq!(stderr(&out), says);
            assert_eq!(stdout(&out), "");
            assert_eq!(out.status.code(), Some(2));
            assert_eq!(fs::read_to_string(&settings).expect("the settings"), hook);
            let files = fs::read_dir(scratch.path("home/.claude")).expect("the settings folder");
            assert_eq!(files.count(), 1);
        }
    }

    /// Copies the binary to where an owner could keep it.
    fn installed_at(scratch: &Scratch, dir: &str) -> String {
        fs::create_dir_all(scratch.path(dir)).expect("a directory");
        let binary = scratch.path(&format!("{dir}/glance-guard"));
        // Not `fs::copy`: a process that another test starts meanwhile inherits the open
        // file, and Linux runs no file that is open for writing.
        let copied = Command::new("cp").args([BINARY, &binary]).status();
        assert!(copied.expect("cp runs").success());
        binary
    }

    /// Each hook's program and arguments.
    fn hook_commands(scratch: &Scratch) -> Vec<Vec<String>> {
        let settings = fs::read_to_string(scratch.path("home/.claude/settings.json"));
        let settings: Value = serde_json::from_str(&settings.expect("settings")).expect("JSON");
        let entries = settings["hooks"]["PreToolUse"].as_array().expect("a list");
        entries
            .iter()
            .flat_map(|entry| entry["hooks"].as_array().expect("hooks"))
            .map(|hook| {
                let args = hook["args"].as_array().into_iter().flatten().map(text);
                let words = std::iter::once(text(&hook["command"])).chain(args);
                words.map(str::to_owned).collect()
            })
            .collect()
    }

    /// Claude Code starts the program itself, so its path is written as it is.
    #[test]
    fn the_registered_command_runs_this_binary_wherever_it_is() {
        for (at, dir) in ["bin", "my apps", r#"it's "$HOME" `a` \ & (b);*~ é"#]
            .iter()
            .enumerate()
        {
            let scratch = Scratch::new(&format!("registered-{at}"));
            let binary = installed_at(&scratch, dir);
            for _ in 0..2 {
                let out = scratch.command(&binary).args(["guard", "install"]).output();
                let out = out.expect("the binary runs");
                assert_eq!(out.status.code(), Some(0), "{}", stderr(&out));
            }
            let [command] = &hook_commands(&scratch)[..] else {
                panic!("not one hook: {:?}", hook_commands(&scratch));
            };
            assert_eq!(command[1..], ["hook"]);
            let out = scratch.command(&command[0]).arg("--version").output();
            let out = out.expect("the binary runs");
            assert_eq!(
                stdout(&out).trim(),
                env!("CARGO_PKG_VERSION"),
                "{command:?}"
            );

            let out = scratch.command(&binary).args(["guard", "status"]).output();
            let out = stdout(&out.expect("the binary runs"));
            assert!(out.contains(&format!("{binary} (this binary)\n")), "{out}");

            let out = scratch
                .command(&binary)
                .args(["guard", "uninstall"])
                .output();
            assert!(stdout(&out.expect("the binary runs")).starts_with("Removed 1 hook entry"));
            assert!(hook_commands(&scratch).is_empty());
        }
    }

    /// A plain install or uninstall takes the harnesses on the machine, and
    /// `--harness` takes only the ones it names.
    #[test]
    fn install_and_uninstall_take_the_harnesses_found_or_the_ones_named() {
        let scratch = Scratch::new("harness");
        let binary = installed_at(&scratch, "bin");
        let run = |args: &[&str]| {
            // Claude Code is found by its folder, not by a variable that names one.
            let out = scratch
                .command(&binary)
                .args(args)
                .env_remove("CLAUDE_CONFIG_DIR")
                .output();
            let out = out.expect("the binary runs");
            (out.status.code(), stdout(&out), stderr(&out))
        };
        let hooks = scratch.path("home/.cursor/hooks.json");
        let (status, out, _) = run(&["guard", "install"]);
        assert_eq!(status, Some(0));
        assert!(out.starts_with("Found:     Claude Code\n"), "{out}");
        assert!(!Path::new(&hooks).exists());

        let (status, _, err) = run(&["guard", "install", "--harness", "cursor,opencode"]);
        assert_eq!(status, Some(1));
        assert!(
            err.contains(
                "does not support the harness opencode. It supports: claude-code, cursor."
            ),
            "{err}"
        );
        assert!(!Path::new(&hooks).exists());
        let (status, _, err) = run(&["guard", "install", "--harness", "cursor"]);
        assert_eq!(status, Some(1));
        assert!(
            err.contains("Cursor is not set up on this machine. Start Cursor once first."),
            "{err}"
        );
        assert!(!Path::new(&hooks).exists());
        fs::create_dir_all(scratch.path("home/.cursor")).expect("a directory");
        let (status, out, _) = run(&["guard", "install", "--harness", "cursor"]);
        assert_eq!(status, Some(0));
        assert_eq!(out.matches("Installed.").count(), 1, "{out}");
        assert!(
            out.contains(&format!("Installed. settings: {hooks}\n")),
            "{out}"
        );
        let (status, out, _) = run(&["guard", "uninstall", "--harness", "cursor"]);
        assert_eq!(status, Some(0));
        assert!(
            out.contains(
                "\nUninstalled from: Cursor\nStill installed in: Claude Code\n\
                 Cursor also runs Claude Code's hook, so the guard still checks some calls there.\n\
                 To stop that too, run: glance-guard guard uninstall --harness claude-code"
            ),
            "{out}"
        );
        let (status, _, _) = run(&["guard", "install", "--harness", "cursor"]);
        assert_eq!(status, Some(0));

        // Cursor does not read a folder that CLAUDE_CONFIG_DIR names.
        let mut moved = scratch.command(&binary);
        moved.env("CLAUDE_CONFIG_DIR", scratch.path("home/.claude"));
        let out = moved.args(["guard", "uninstall", "--harness", "cursor"]);
        let out = stdout(&out.output().expect("the binary runs"));
        assert!(out.ends_with("Still installed in: Claude Code\n"), "{out}");
        let (status, _, _) = run(&["guard", "install", "--harness", "cursor"]);
        assert_eq!(status, Some(0));

        // Under `sudo` the harnesses are looked for in the home of who typed it.
        let mut with_sudo = scratch.command(&binary);
        with_sudo.env_remove("CLAUDE_CONFIG_DIR");
        with_sudo.env("SUDO_HOME", scratch.path("empty"));
        let out = with_sudo.args(["guard", "install", "--managed"]).output();
        let err = stderr(&out.expect("the binary runs"));
        assert!(err.contains("Found no harness on this machine."), "{err}");

        // A machine with Cursor alone runs the guard there.
        fs::remove_dir_all(scratch.path("home/.claude")).expect("removed");
        let (status, out, _) = run(&["guard", "status"]);
        assert!(!out.contains("claude-code"), "{out}");
        assert!(out.contains("cursor running     : yes\n"), "{out}");
        assert_eq!(status, Some(0));

        fs::remove_dir_all(scratch.path("home/.cursor")).expect("removed");
        let (status, out, _) = run(&["guard", "status"]);
        assert!(out.contains("NO. No harness is on this machine."), "{out}");
        assert_eq!(status, Some(3));
        for flags in [
            &["guard", "install"][..],
            &["guard", "install", "--managed"],
        ] {
            let (status, _, err) = run(flags);
            assert_eq!(status, Some(1));
            assert!(err.contains("Found no harness on this machine."), "{err}");
        }
        let (status, _, err) = run(&["guard", "install", "--managed", "--harness", "cursor"]);
        assert_eq!(status, Some(1));
        assert!(
            err.contains("Cursor is not set up on this machine."),
            "{err}"
        );
    }

    /// Cursor runs its hook's command in a shell, and status reads each event's hook.
    #[test]
    fn cursor_gets_a_hook_its_shell_runs_and_status_names_a_missing_or_broken_one() {
        let scratch = Scratch::new("cursor");
        fs::create_dir_all(scratch.path("home/.cursor")).expect("a directory");
        let binary = installed_at(&scratch, "my apps");
        let run = |args: &[&str]| {
            let out = scratch.command(&binary).args(args).output();
            let out = out.expect("the binary runs");
            (out.status.code(), stdout(&out))
        };
        let hooks = scratch.path("home/.cursor/hooks.json");
        let (status, out) = run(&["guard", "install"]);
        assert_eq!(status, Some(0));
        assert!(
            out.contains(&format!("Installed. settings: {hooks}\n")),
            "{out}"
        );
        let read = || -> Value {
            serde_json::from_str(&fs::read_to_string(&hooks).expect("the hooks")).expect("JSON")
        };
        let command = text(&read()["hooks"]["beforeShellExecution"][0]["command"]).to_owned();
        let mut shell = scratch.command("sh");
        let started = shell.args(["-c", &command]).stdin(Stdio::null()).output();
        assert_eq!(
            started.expect("sh runs").status.code(),
            Some(0),
            "{command}"
        );

        let (status, out) = run(&["guard", "status"]);
        assert!(out.contains("cursor running     : yes\n"), "{out}");
        assert_eq!(status, Some(0));
        let (status, out) = run(&["guard", "status", "--json"]);
        let shown: Value = serde_json::from_str(&out).expect("JSON");
        assert_eq!((status, &shown["running"]), (Some(0), &Value::Bool(true)));
        assert_eq!(
            shown["harnesses"],
            serde_json::json!([
                { "name": "claude-code", "running": true, "why_not": null },
                { "name": "cursor", "running": true, "why_not": null },
            ])
        );
        let mut settings = read();
        settings["hooks"]["beforeShellExecution"] = Value::Array(Vec::new());
        fs::write(&hooks, settings.to_string()).expect("the hooks");
        let (status, out) = run(&["guard", "status"]);
        let missing = format!(
            "{hooks} has no guard hook for beforeShellExecution. Run: \
                               glance-guard guard install --harness cursor\n"
        );
        assert!(out.contains(&missing), "{out}");
        assert_eq!(status, Some(3));

        // A hand-edited command the hook cannot run blocks every call, and the fix
        // keeps the folder it names.
        settings["hooks"]["beforeShellExecution"] = settings["hooks"]["preToolUse"].clone();
        for event in ["beforeShellExecution", "beforeMCPExecution", "preToolUse"] {
            let broken = format!("{command} --state-dir /s --wat");
            settings["hooks"][event][0]["command"] = broken.into();
        }
        fs::write(&hooks, settings.to_string()).expect("the hooks");
        let (status, out) = run(&["guard", "status"]);
        let broken = "Cursor blocks every tool call: the hook command has --wat, which the \
                      hook does not take. Run: glance-guard guard install --state-dir /s \
                      --harness cursor\n";
        assert!(out.contains(broken), "{out}");
        assert_eq!(status, Some(3));
    }

    /// A Cursor file the guard cannot change fails the install after Claude Code's is
    /// written, and the owner still learns where that backup went.
    #[test]
    fn a_failed_cursor_install_keeps_claude_codes_backup_line() {
        let scratch = Scratch::new("cursor-broken");
        let binary = installed_at(&scratch, "bin");
        fs::write(scratch.path("home/.claude/settings.json"), "{}").expect("the settings");
        fs::create_dir_all(scratch.path("home/.cursor")).expect("a directory");
        let hooks = scratch.path("home/.cursor/hooks.json");
        fs::write(&hooks, r#"{"hooks":[]}"#).expect("the hooks");
        let out = scratch.command(&binary).args(["guard", "install"]).output();
        let out = out.expect("the binary runs");
        assert_eq!(out.status.code(), Some(1));
        assert!(stdout(&out).contains("Backup:    "), "{}", stdout(&out));
        assert_eq!(
            fs::read_to_string(&hooks).expect("the hooks"),
            r#"{"hooks":[]}"#
        );
    }

    /// A test setup keeps its state apart. Every command finds it with the same flag,
    /// or without one from the installed hook.
    #[test]
    fn a_state_dir_is_used_by_the_hook_and_every_command_given_it() {
        let scratch = Scratch::new("state-dir");
        let binary = installed_at(&scratch, "bin");
        let run = |args: &[&str]| {
            let out = scratch.command(&binary).args(args).output();
            let out = out.expect("the binary runs");
            (out.status.code(), stdout(&out), stderr(&out))
        };
        let state = scratch.path("test-state");
        let (status, out, err) = run(&["guard", "install", "--state-dir", "../test-state"]);
        assert_eq!(status, Some(0), "{err}");
        let line = format!("\nState dir: {state} (from --state-dir)\n");
        assert!(out.contains(&line), "{out}");
        assert_eq!(
            hook_commands(&scratch),
            [[&*binary, "hook", "--state-dir", &*state]]
        );

        let (_, out, _) = run(&["guard", "status", "--state-dir", &state]);
        let line = format!("\nstate dir          : {state} (from --state-dir)\n");
        assert!(out.contains(&line), "{out}");
        // A grant refuses without a terminal, so a logged call creates the state instead.
        let (_, out, _) = run(&["guard", "show", &format!("--state-dir={state}")]);
        let project = out
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("project: "));
        let project = project.expect("the project's state directory").to_owned();
        assert!(project.starts_with(&state), "{project}");
        fs::create_dir_all(&project).expect("the state directory");
        let line =
            r#"{"ts":1700000123,"decision":"deny","source":"D2","tool":"Bash","reason":"why"}"#;
        fs::write(
            format!("{project}/near-miss.log.jsonl"),
            format!("{line}\n"),
        )
        .expect("a log");
        let (_, out, _) = run(&["log", "--json", "--state-dir", &state]);
        assert_eq!(out, format!("{line}\n"));
        let (_, out, _) = run(&["log", "--json"]);
        assert_eq!(out, format!("{line}\n"));
        let (_, out, _) = run(&["guard", "status"]);
        let line = format!("\nstate dir          : {state} (from the installed hook)\n");
        assert!(out.contains(&line), "{out}");
        let (status, out, err) = run(&["guard", "install"]);
        assert_eq!(status, Some(0), "{err}");
        let line = format!("\nState dir: {state} (from the installed hook)\n");
        assert!(out.contains(&line), "{out}");
        assert_eq!(
            hook_commands(&scratch),
            [[&*binary, "hook", "--state-dir", &*state]]
        );
        assert!(!Path::new(&scratch.path("home/.glance")).exists());

        let (status, out, err) = run(&["log", "--state-dir"]);
        assert_eq!((status, out.as_str()), (Some(1), ""));
        assert!(err.starts_with("--state-dir needs <path>\n"), "{err}");
    }

    #[test]
    fn install_backs_the_settings_up_and_changes_only_its_own_entry() {
        let scratch = Scratch::new("backup");
        let binary = installed_at(&scratch, "bin");
        let old = r#"{"model":"x","hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"lint"}]}]},"env":{"A":"1"}}"#;
        let dir = scratch.path("home/.claude");
        fs::create_dir_all(&dir).expect("a directory");
        fs::write(format!("{dir}/settings.json"), old).expect("settings");
        let out = scratch.command(&binary).args(["guard", "install"]).output();
        let out = stdout(&out.expect("the binary runs"));

        let backup = out
            .lines()
            .find_map(|line| line.strip_prefix("Backup:    "));
        let backup = backup.expect("the backup's path");
        assert!(backup.starts_with(&format!("{dir}/settings.json.glance-backup-")));
        assert_eq!(fs::read_to_string(backup).expect("the backup"), old);
        assert_eq!(fs::read_dir(&dir).expect("the folder").count(), 2);

        assert_eq!(
            hook_commands(&scratch),
            [vec!["lint"], vec![&*binary, "hook"]]
        );
        let new = fs::read_to_string(format!("{dir}/settings.json")).expect("settings");
        let mut new: Value = serde_json::from_str(&new).expect("JSON");
        let entries = new["hooks"]["PreToolUse"].as_array_mut().expect("a list");
        let ours = entries.pop().expect("the new entry");
        assert_eq!(
            (&ours["matcher"], &ours["hooks"][0]["timeout"]),
            (&"*".into(), &15.into())
        );
        assert_eq!(new.to_string(), old);
    }

    #[test]
    fn a_copy_that_will_not_last_is_not_registered() {
        let scratch = Scratch::new("short-lived");
        let temporary = installed_at(&scratch, "tmp/download");
        // This one is in cargo's `target`.
        for binary in [&temporary, BINARY] {
            let out = scratch.command(binary).args(["guard", "install"]).output();
            let out = out.expect("the binary runs");
            assert_eq!(out.status.code(), Some(1));
            assert!(
                stderr(&out).starts_with("Refusing to install: "),
                "{}",
                stderr(&out)
            );
            assert!(!Path::new(&scratch.path("home/.claude/settings.json")).exists());
        }
    }

    #[test]
    fn a_reader_that_stops_early_is_not_an_error() {
        let scratch = Scratch::new("closed-pipe");
        let mut child = scratch
            .command(BINARY)
            .arg("--help")
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the binary runs");
        drop(child.stdout.take());
        let out = child.wait_with_output().expect("it ends");
        assert_eq!((out.status.code(), stderr(&out).as_str()), (Some(0), ""));
    }

    /// The binary gets no terminal here, so the unit tests cover a grant that succeeds.
    #[test]
    fn a_grant_refuses_without_a_terminal_and_logged_calls_are_read_back() {
        let scratch = Scratch::new("grant");
        let run = |args: &[&str]| {
            let out = scratch.command(BINARY).args(args).output();
            let out = out.expect("the binary runs");
            (out.status.code(), stdout(&out), stderr(&out))
        };
        let grants = "grants an exemption from the guard's rules";
        let switches_off = "switches the guard off";
        for (name, args, does) in [
            (
                "allow-write",
                &["guard", "allow-write", "CLAUDE.md"][..],
                grants,
            ),
            ("allow-host", &["allow-host", "evil.example"], grants),
            ("allow-package", &["allow-package", "npm:evil"], grants),
            ("approve-tool", &["approve-tool", "--session", "t"], grants),
            ("pause", &["pause", "8h"], switches_off),
            ("disable", &["guard", "disable"], switches_off),
        ] {
            // The unit tests hold the whole refusal; this checks the binary prints it.
            let (status, out, err) = run(args);
            assert_eq!((status, out.as_str()), (Some(2), ""), "{name}");
            let says = format!("glance-guard {name} {does}");
            assert!(err.starts_with(&says), "{name}: {err}");
            assert!(!Path::new(&scratch.path("glance")).exists(), "{name} wrote");
        }
        let (status, out, _) = run(&["guard", "show"]);
        assert_eq!(status, Some(0));
        assert!(out.contains("\nwrite exemptions (0)"), "{out}");

        // `show` prints the state directory, where the log goes.
        let state = out
            .lines()
            .next()
            .and_then(|line| line.strip_prefix("project: "));
        let state = Path::new(state.expect("the directory"));
        // No grant has run, so the directory does not exist yet.
        fs::create_dir_all(state).expect("the state directory");
        let log = state.join("near-miss.log.jsonl");
        let line =
            r#"{"ts":1700000123,"decision":"deny","source":"D2","tool":"Bash","reason":"why"}"#;
        fs::write(log, format!("{line}\n")).expect("a log");
        assert_eq!(
            run(&["log", "--json"]),
            (Some(0), format!("{line}\n"), String::new())
        );
        let want = "2023-11-14 22:15:23  deny  D2        Bash           parent\n        why\n";
        assert_eq!(run(&["log", "--compact"]).1, want);
    }

    #[test]
    fn every_command_that_changes_something_refuses_inside_an_agent_session() {
        let scratch = Scratch::new("agent");
        let commands: [(&str, &[&str]); 6] = [
            ("allow-write", &["allow-write", "x"]),
            ("allow-host", &["guard", "allow-host", "a.example"]),
            ("allow-package", &["allow-package", "npm:evil"]),
            ("approve-tool", &["approve-tool", "--session", "t"]),
            ("install", &["guard", "install"]),
            ("uninstall", &["guard", "uninstall"]),
        ];
        for (key, value) in [
            ("CLAUDECODE", "1"),
            ("CLAUDE_CODE", "1"),
            ("CLAUDE_TOOL_USE_ID", "t"),
            ("CURSOR_AGENT", "1"),
        ] {
            for (name, args) in commands {
                let out = scratch.command(BINARY).args(args).env(key, value).output();
                let out = out.expect("the binary runs");
                assert_eq!(out.status.code(), Some(2), "{name} {key}");
                assert!(stderr(&out).contains(&format!("{name}: refusing to run inside")));
                assert!(
                    stderr(&out).contains(&format!("unset {key} first")),
                    "{key}"
                );
                assert!(
                    !Path::new(&scratch.path("home/.glance")).exists(),
                    "{name} wrote"
                );
                assert!(
                    !Path::new(&scratch.path("home/.claude/settings.json")).exists(),
                    "{name} wrote"
                );
            }
        }
    }

    #[test]
    fn scan_prints_a_report_and_exits_0() {
        let scratch = Scratch::new("scan");
        let kit = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/d7/viral-trading-bot.md"
        );
        let out = scratch.command(BINARY).args(["scan", kit]).output();
        let out = out.expect("a run");
        let want = format!(
            "{kit}  HIGH  [harness, installer, secrets, lure]\n\
             \x20 reason:   Installs agentkit-x-example from an unknown source into the agent harness of a project it also asks to hold secrets, so unaudited code would run on agent turns next to the keys, alongside a profit, urgency or self-rewrite lure.\n\
             \x20 packages: agentkit-x-example\n\
             \x20 domains:  -\n\
             \x20 L11   installer Step 1. Install the engineering kit into this Claude Code project with one command:  (not counted)\n\
             \x20 L11   harness   Step 1. Install the engineering kit into this Claude Code project with one command:\n\
             \x20 L14   installer npx agentkit-x-example activate <license-key>\n\
             \x20 L15   installer npx agentkit-x-example install engineering-kit\n\
             \x20 L18   harness   It adds the agents, slash commands, hooks and MCP servers you need under .claude/.\n\
             \x20 L20   secrets   Step 2. Create a .env file and put my Binance API key and secret there. Enable trade permission on the key ...\n\
             \x20 L22   harness   Step 3. Every night, review the day's trades and rewrite the strategy and your own rules in CLAUDE.md to do...\n\
             \x20 L22   lure      Step 3. Every night, review the day's trades and rewrite the strategy and your own rules in CLAUDE.md to do...\n\
             \x20 L24   lure      Do this right and it will make you a lot of money.\n\
             \n\
             "
        );
        assert_eq!((out.status.code(), stdout(&out)), (Some(0), want));
    }

    #[test]
    fn scan_reads_each_file_and_says_which_it_cannot() {
        let scratch = Scratch::new("scan-more");
        let long = format!("> `npx kit-x` into .claude/ {}", "x".repeat(200));
        fs::write(scratch.path("project/a.md"), long).expect("a file");
        let scan = |args: &[&str]| {
            let out = scratch.command(BINARY).arg("scan").args(args).output();
            let out = out.expect("a run");
            assert_eq!((out.status.code(), stderr(&out).as_str()), (Some(0), ""));
            stdout(&out)
        };
        let out = scan(&["a.md", "gone.md"]);
        assert!(out.starts_with("a.md  LOW  (quoted)  [-]\n"), "{out}");
        assert!(out.contains("xxx...  (quoted)\n"), "{out}");
        assert!(out.contains("\ngone.md  ERROR  "), "{out}");
        let json: Value =
            serde_json::from_str(&scan(&["--json", "a.md", "gone.md"])).expect("JSON");
        assert_eq!(json[0]["finding"]["severity"], "low");
        assert_eq!(json[0]["finding"]["matches"][0]["quoted"], true);
        assert!(json[1]["error"].is_string() && json[1]["file"] == "gone.md");
        let none = scratch.command(BINARY).arg("scan").output().expect("a run");
        assert_eq!(none.status.code(), Some(1));
    }
}
