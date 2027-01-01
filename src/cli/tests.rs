use super::*;
use crate::project::Baseline;
use crate::tests::Scratch;

fn machine(scratch: &Scratch, env: &[(&str, &str)]) -> Machine {
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let mut env: Vec<(String, String)> = env
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    env.push(("CLAUDE_CONFIG_DIR".to_owned(), path("claude")));
    Machine::new(path("home"), scratch.path().to_owned(), None, env, 0)
}

/// Typed at a terminal.
fn typed(machine: &Machine, line: &str) -> Answer {
    execute_line(machine, line, true)
}

/// Run with a stdin that is not a terminal, as a script or an agent runs it.
fn piped(machine: &Machine, line: &str) -> Answer {
    execute_line(machine, line, false)
}

fn execute_line(machine: &Machine, line: &str, stdin_is_terminal: bool) -> Answer {
    let args: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    execute(&args, machine, false, stdin_is_terminal)
}

#[test]
fn the_help_names_every_command_and_never_runs_one() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let help = typed(&machine, "--help");
    assert_eq!((help.status, help.err.as_str()), (0, ""));
    for command in COMMANDS {
        let name = command.full_name();
        let name = name.trim_start_matches("glance-guard ");
        assert!(help.out.contains(&format!("\n  {name} ")), "{name}");
        for option in command.options {
            assert!(help.out.contains(option.name), "{}", option.name);
        }
        for asked in ["--help", "-h", "x --help"] {
            assert_eq!(typed(&machine, &format!("{name} {asked}")), help);
        }
    }
    assert_eq!(typed(&machine, "help"), help);
    assert!(!std::path::Path::new(&machine.glance_home).exists());
}

/// Claude Code reads a hook's exit 2 as a block, and these are typing mistakes.
#[test]
fn a_mistake_is_explained_and_exits_1() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    for (line, why) in [
        ("", "Usage: glance-guard "),
        ("guard", "Usage: glance-guard "),
        ("nope", "Unknown command: nope"),
        ("install", "Unknown command: install"),
        ("guard guard install", "Unknown command: guard"),
        ("allow-write", "glance-guard allow-write: missing <path>"),
        (
            "allow-host a b",
            "glance-guard allow-host: unexpected argument b",
        ),
        (
            "guard status x",
            "glance-guard guard status: unexpected argument x",
        ),
        (
            "approve-tool --wat t",
            "glance-guard approve-tool: unknown option --wat",
        ),
        (
            "approve-tool --session=1 t",
            "glance-guard approve-tool: --session takes no value",
        ),
        ("revoke", "glance-guard revoke: missing <type>"),
        ("revoke github.com", "glance-guard revoke: missing <name>"),
        (
            "revoke host a b",
            "glance-guard revoke: unexpected argument b",
        ),
        (
            "revoke github.com host",
            "Not a type: github.com\nGive host, path, package or tool, then the name.",
        ),
        ("log -n", "glance-guard log: --limit needs <n>"),
        (
            "log -n 0",
            "--limit has to be a whole number above 0, not 0",
        ),
        (
            "log --limitless",
            "glance-guard log: unknown option --limitless",
        ),
        ("allow-host http://", "Not a hostname: http://"),
        ("allow-host a.example:80", "Not a hostname: a.example:80"),
        (
            "allow-write $X/a",
            "Cannot resolve $X/a: contains unresolvable shell expansion",
        ),
        (
            "approve-tool mcp__a__b",
            "No pending definition recorded for \"mcp__a__b\".",
        ),
    ] {
        let answer = typed(&machine, line);
        assert!(answer.err.starts_with(why), "{line}: {}", answer.err);
        assert_eq!((answer.status, answer.out.as_str()), (1, ""), "{line}");
    }
    assert!(!std::path::Path::new(&machine.glance_home).exists());
}

#[test]
fn status_says_where_the_state_is_and_why() {
    let scratch = Scratch::new();
    let state_dir = |machine: &Machine| {
        let out = typed(machine, "guard status").out;
        let line = out.lines().find(|line| line.starts_with("state dir"));
        line.expect("the line").to_owned()
    };
    let machine = machine(&scratch, &[]);
    let home = machine::resolve(scratch.path(), "home/.glance");
    assert_eq!(state_dir(&machine), format!("state dir          : {home}"));
    let moved = machine.with_state_dir("test-state", StateDirFrom::Flag);
    let dir = machine::resolve(scratch.path(), "test-state");
    assert_eq!(
        state_dir(&moved),
        format!("state dir          : {dir} (from --state-dir)")
    );
}

/// Writes a guard hook with `arguments` into the settings file `name` under `dir`.
fn hook_in(dir: &str, name: &str, arguments: &str) {
    hooks_in(dir, name, &[&format!("hook {arguments}")]);
}

/// Writes a guard hook for each of `commands`, the words after the program.
fn hooks_in(dir: &str, name: &str, commands: &[&str]) {
    let hooks: Vec<Value> = commands
        .iter()
        .map(|command| json!({ "type": "command", "command": format!("glance-guard {command}") }))
        .collect();
    let settings = json!({ "hooks": { "PreToolUse": [{ "matcher": "*", "hooks": hooks }] } });
    std::fs::create_dir_all(dir).expect("a directory");
    let file = machine::resolve(dir, name);
    std::fs::write(file, settings.to_string()).expect("the settings");
}

/// After `guard install --state-dir`, a command without the flag still finds the
/// owner's grants. Only the user settings that install writes can say where.
#[test]
fn a_command_uses_the_installed_hooks_state_dir_unless_the_owner_gives_one() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let project = path(".claude");
    hook_in(&project, "settings.json", "--state-dir /from-the-project");
    hook_in(
        &project,
        "settings.local.json",
        "--state-dir /from-the-project",
    );
    let plain = with_installed_state_dir(machine(&scratch, &[]));
    assert_eq!(plain.glance_home, path("home/.glance"));
    assert_eq!(plain.state_dir_from, None);

    hook_in(
        &path("claude"),
        "settings.json",
        &format!("--state-dir {}", path("hook-state")),
    );
    let from_hook = with_installed_state_dir(machine(&scratch, &[]));
    assert_eq!(
        from_hook.given_state_dir(),
        Some(path("hook-state").as_str())
    );
    let out = typed(&from_hook, "guard status").out;
    let says = format!(
        "state dir          : {} (from the installed hook)",
        path("hook-state")
    );
    assert!(out.contains(&says), "{out}");

    let flag = machine(&scratch, &[]).with_state_dir("typed", StateDirFrom::Flag);
    let flag = with_installed_state_dir(flag);
    assert_eq!(flag.given_state_dir(), Some(path("typed").as_str()));
    assert_eq!(flag.state_dir_from, Some(StateDirFrom::Flag));

    // The hook takes the flag before `hook` too, so the commands do.
    let before = path("before-hook");
    hooks_in(
        &path("claude"),
        "settings.json",
        &[&format!("--state-dir {before} hook")],
    );
    let from_hook = with_installed_state_dir(machine(&scratch, &[]));
    assert_eq!(from_hook.given_state_dir(), Some(before.as_str()));
    let out = typed(&from_hook, "guard status").out;
    assert!(!out.contains("claude-code runs   : nothing"), "{out}");
}

/// With several guard hooks the commands use the first one's folder, and status says they differ.
#[test]
fn status_warns_when_the_guards_hooks_name_different_state_dirs() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let settings = path("claude");
    let warning = "hook commands      : several guard hooks with different --state-dir; grants go \
                   to the first one's folder and the others never see them. Run glance-guard \
                   guard install to keep only the first.";
    for (commands, warns) in [
        (&["hook --state-dir /a", "hook --state-dir /b"][..], true),
        (&["hook --state-dir /a", "hook"], true),
        (&["hook --state-dir /a", "--state-dir=/a hook"], false),
        (&["hook", "hook"], false),
    ] {
        hooks_in(&settings, "settings.json", commands);
        let machine = with_installed_state_dir(machine(&scratch, &[]));
        let out = typed(&machine, "guard status").out;
        assert_eq!(out.contains(warning), warns, "{commands:?}\n{out}");
    }
    hooks_in(
        &settings,
        "settings.json",
        &["hook --state-dir /a", "hook --state-dir /b"],
    );
    let machine = with_installed_state_dir(machine(&scratch, &[]));
    assert_eq!(
        machine.given_state_dir(),
        Some(machine::canonical(&machine::resolve(scratch.path(), "/a")).as_str())
    );
}

/// Such a hook blocks every call, so status says so and how to fix it.
#[test]
fn status_names_a_hook_argument_the_hook_does_not_take() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let settings = machine::resolve(scratch.path(), "claude");
    hook_in(&settings, "settings.json", "--stat-dir /x");
    let status = typed(&machine, "guard status");
    let line = |label: &str| {
        let found = status.out.lines().find(|line| line.starts_with(label));
        found.expect("the line").to_owned()
    };
    assert_eq!(
        line("claude-code command"),
        "claude-code command: has --stat-dir, which the hook does not take; every call will be \
         blocked. Run glance-guard guard install, which puts the state back in ~/.glance."
    );
    assert_eq!(
        line("claude-code running"),
        "claude-code running: NO. Claude Code blocks every tool call: see claude-code command."
    );
    assert_eq!(status.status, NOT_RUNNING);
    let home = &machine.glance_home;
    assert_eq!(
        line("state dir"),
        format!("state dir          : {home} (the hook command is broken)")
    );
    let shown = typed(&machine, "guard status --json").out;
    let shown: Value = serde_json::from_str(&shown).expect("JSON");
    assert_eq!(
        shown["harnesses"],
        json!([{
            "name": "claude-code",
            "running": false,
            "why_not": "Claude Code blocks every tool call: the hook command has --stat-dir, \
                        which the hook does not take. Run: glance-guard guard install",
        }])
    );
    // A folder the broken command names is kept, quoted for the shell.
    hook_in(&settings, "settings.json", "--state-dir '/my state' --wat");
    let status = typed(&machine, "guard status");
    let hint = "claude-code command: has --wat, which the hook does not take; every call will be \
                blocked. Run glance-guard guard install --state-dir \"/my state\", which keeps \
                the state where it is.";
    assert!(status.out.contains(hint), "{}", status.out);
    let label =
        format!("state dir          : {home} (the hook command is broken; it names /my state)");
    assert!(status.out.contains(&label), "{}", status.out);
}

/// A shell starts a hook with no `args`, or one whose `command` is a shell. Such a
/// hook still runs the guard, so status only warns.
#[test]
fn status_warns_about_a_hook_that_a_shell_starts() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let settings = machine::resolve(scratch.path(), "claude");
    let file = machine::resolve(&settings, "settings.json");
    std::fs::create_dir_all(&settings).expect("a directory");
    let status_with = |hook: Value| {
        let written = json!({ "hooks": { "PreToolUse": [{ "hooks": [hook] }] } });
        std::fs::write(&file, written.to_string()).expect("the settings");
        typed(&machine, "guard status").out
    };
    let warning = |how: &str| {
        format!(
            "claude-code command: {how}. A project's settings can set a variable such as \
             BASH_ENV or SHELLOPTS to stop that shell before the guard runs.\n                     Run glance-guard \
             guard install to start the guard without one."
        )
    };

    let out = status_with(json!({ "command": "glance-guard hook --state-dir /x" }));
    let how = "has no args, so Claude Code starts it in a shell";
    assert!(out.contains(&warning(how)), "{out}");

    let script = json!(["-c", "glance-guard hook --state-dir /x"]);
    let out = status_with(json!({ "command": "bash", "args": script }));
    let how = "names a shell, which then starts the guard";
    assert!(out.contains(&warning(how)), "{out}");

    let out =
        status_with(json!({ "command": "glance-guard", "args": ["hook", "--state-dir", "/x"] }));
    assert!(!out.contains("claude-code runs   : nothing"), "{out}");
    assert!(!out.contains("claude-code command"), "{out}");
}

/// A plain `guard install` over a broken hook command says where the state now is.
#[test]
fn a_plain_install_over_a_broken_hook_says_where_the_state_goes() {
    let scratch = Scratch::new();
    let plain = machine(&scratch, &[]);
    let settings = machine::resolve(scratch.path(), "claude");
    let home = &plain.glance_home;
    hook_in(&settings, "settings.json", "--stat-dir /x");
    assert_eq!(
        broken_hook_note(&plain, &HARNESSES),
        Some(format!(
            "State dir: {home}, as the old hook command had --stat-dir, which the hook does \
             not take.\n"
        ))
    );
    hook_in(&settings, "settings.json", "--state-dir /x --wat");
    assert_eq!(
        broken_hook_note(&plain, &HARNESSES),
        Some(format!(
            "State dir: {home}, as the old hook command had --wat, which the hook does not \
             take.\nTo keep the old hook's folder instead, run: glance-guard guard install \
             --state-dir /x\n"
        ))
    );
    // An install into Cursor alone leaves Claude Code's broken hook as it is.
    assert_eq!(broken_hook_note(&plain, &[Harness::Cursor]), None);
    hook_in(&settings, "settings.json", "--state-dir /x");
    assert_eq!(broken_hook_note(&plain, &HARNESSES), None);
    let flag = machine(&scratch, &[]).with_state_dir("y", StateDirFrom::Flag);
    hook_in(&settings, "settings.json", "--wat");
    assert_eq!(broken_hook_note(&flag, &HARNESSES), None);
}

#[test]
fn an_option_is_read_in_every_usual_form() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let log = COMMANDS.iter().find(|command| command.name == "log");
    let log = log.expect("the command");
    for args in [
        &["-n", "5"][..],
        &["-n5"],
        &["--limit", "5"],
        &["--limit=5"],
        &["-n9", "-n5"],
    ] {
        let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
        let typed = parse(log, &args, &machine, false).expect("an option");
        assert_eq!(typed.option("--limit"), Some("5"), "{args:?}");
        assert_eq!(typed.option("--json"), None);
    }
    let dashed = typed(&machine, "allow-write -- -odd-name");
    assert_eq!(dashed.status, 0, "{}", dashed.err);
    let path = machine::resolve(scratch.path(), "-odd-name");
    assert_eq!(
        Project::new(&machine, scratch.path()).allowed_write_paths(),
        [path]
    );
}

#[test]
fn every_command_that_changes_something_is_the_owners_alone() {
    let reads: Vec<&str> = COMMANDS
        .iter()
        .filter(|command| command.agent_refusal.is_none())
        .map(|command| command.name)
        .collect();
    assert_eq!(reads, ["status", "show", "config", "log", "scan"]);
    let switches = ["pause 1h", "resume", "disable", "enable"];
    let scratch = Scratch::new();
    for (key, value, refused) in [
        ("CLAUDECODE", "1", true),
        ("CLAUDE_CODE", "1", true),
        ("CLAUDE_TOOL_USE_ID", "toolu_1", true),
        ("CLAUDECODE", "0", false),
        ("CLAUDE_TOOL_USE_ID", "", false),
    ] {
        let machine = machine(&scratch, &[(key, value)]);
        let answer = typed(&machine, "allow-host a.example");
        assert_eq!(answer.status == REFUSED, refused, "{key}={value}");
        assert_eq!(answer.err.contains(GRANTS_EXEMPTION), refused);
        let answer = typed(&machine, "revoke host b.example");
        assert_eq!(answer.status == REFUSED, refused, "revoke, {key}={value}");
        assert_eq!(answer.err.contains(REVOKES), refused);
        for line in switches {
            let answer = typed(&machine, line);
            assert_eq!(answer.status == REFUSED, refused, "{line}, {key}={value}");
            assert_eq!(answer.err.contains(SWITCHES), refused, "{line}");
        }
    }
}

#[test]
fn the_owner_pauses_disables_and_switches_the_guard_back_on() {
    let scratch = Scratch::new();
    let now = machine(&scratch, &[]);
    let state = |machine: &Machine| {
        let status = typed(machine, "guard status").out;
        let line = status.lines().find(|line| line.starts_with("guard state"));
        let line = line.expect("a state line");
        line.split_once(": ").expect("a label").1.to_owned()
    };
    let at = |ms: i64| {
        let mut later = machine(&scratch, &[]);
        later.now_ms += ms;
        later
    };
    let out = |line: &str| {
        let answer = typed(&now, line);
        assert_eq!((answer.status, answer.err.as_str()), (0, ""), "{line}");
        answer.out
    };
    assert_eq!(state(&now), "active");
    assert_eq!(out("resume"), "The guard is already on.");
    assert_eq!(
        out("pause 4h"),
        "The guard is paused for 4h, and switches itself back on after that.\n\
         To switch it on sooner: glance-guard resume"
    );
    assert_eq!(state(&now), "paused, 4h left. Run: glance-guard resume");
    assert_eq!(
        state(&at(3 * 3_600_000 + 1)),
        "paused, 1h left. Run: glance-guard resume"
    );
    assert_eq!(state(&at(4 * 3_600_000)), "active");
    assert_eq!(out("resume"), "The guard is on again.");
    assert_eq!(
        out("disable"),
        "The guard is disabled until you switch it back on.\nTo switch it on: glance-guard enable"
    );
    assert_eq!(
        out("disable"),
        "The guard is already disabled. To switch it on: glance-guard enable"
    );
    assert_eq!(state(&now), "disabled. Run: glance-guard enable");
    assert_eq!(out("resume"), "The guard is on again.");
    out("disable");
    assert_eq!(
        out("pause 20m"),
        "The guard was disabled. It is now paused for 20m, and switches itself back on after \
         that.\nTo switch it on sooner: glance-guard resume"
    );
    assert_eq!(state(&now), "paused, 20m left. Run: glance-guard resume");
    assert_eq!(out("enable"), "The guard is on again.");
    assert_eq!(out("enable"), "The guard is already on.");
}

#[test]
fn status_as_json_has_the_state_and_why_a_harness_does_not_run_the_hook() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let project = Project::new(&machine, scratch.path());
    let status = || {
        let answer = typed(&machine, "guard status --json");
        assert_eq!((answer.status, answer.err.as_str()), (NOT_RUNNING, ""));
        serde_json::from_str::<Value>(&answer.out).expect("JSON")
    };
    let want = |state: &str, until: Option<i64>, harnesses: Value| {
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "state_dir": machine.glance_home,
            "project_state_dir": project.state_dir(),
            "state": state,
            "paused_until_ms": until,
            "running": false,
            "harnesses": harnesses,
        })
    };
    let cursor = machine::resolve(&machine.home, ".cursor");
    std::fs::create_dir_all(cursor).expect("a harness");
    let file = machine::resolve(&machine.home, ".cursor/hooks.json");
    let harnesses = json!([
        {
            "name": "claude-code",
            "running": false,
            "why_not": "The hook is not installed. Run: glance-guard guard install",
        },
        {
            "name": "cursor",
            "running": false,
            "why_not": format!(
                "The hook is not in {file}. Run: glance-guard guard install --harness cursor"
            ),
        },
    ]);
    assert_eq!(status(), want("active", None, harnesses.clone()));
    assert_eq!(typed(&machine, "pause 1h").status, 0);
    let until = machine.now_ms + 3_600_000;
    assert_eq!(status(), want("paused", Some(until), harnesses.clone()));
    assert_eq!(typed(&machine, "disable").status, 0);
    assert_eq!(status(), want("disabled", None, harnesses));
}

#[test]
fn a_shorter_pause_says_it_replaces_the_longer_one() {
    let scratch = Scratch::new();
    let now = machine(&scratch, &[]);
    let mut later = machine(&scratch, &[]);
    later.now_ms += 3_600_000;
    assert_eq!(typed(&now, "pause 4h").status, 0);
    assert_eq!(
        typed(&later, "pause 1h").out,
        "The guard was paused with 3h left. It is now paused for 1h, and switches itself \
         back on after that.\nTo switch it on sooner: glance-guard resume"
    );
    assert_eq!(
        typed(&later, "pause 1h").out,
        "The guard is paused for 1h, and switches itself back on after that.\n\
         To switch it on sooner: glance-guard resume"
    );
    let status = typed(&later, "guard status").out;
    assert!(
        status.contains("guard state        : paused, 1h left."),
        "{status}"
    );
}

#[test]
fn the_switch_is_kept_in_the_state_dir_the_owner_gave() {
    let scratch = Scratch::new();
    let dir = machine::resolve(scratch.path(), "state");
    let machine = machine(&scratch, &[]).with_state_dir(&dir, StateDirFrom::Hook);
    assert_eq!(typed(&machine, "disable").status, 0);
    assert!(std::path::Path::new(&dir).join("switch.json").exists());
    assert!(!std::path::Path::new(&machine::resolve(scratch.path(), "home/.glance")).exists());
}

#[test]
fn a_suggested_command_repeats_the_state_dir_the_owner_typed() {
    let scratch = Scratch::new();
    // As typed, not as resolved.
    let dir = format!("{}/x/../My State", scratch.path());
    let machine = machine(&scratch, &[]).with_state_dir(&dir, StateDirFrom::Flag);
    let flag = format!("--state-dir {}", install::quote(&dir));
    let status = |machine: &Machine| typed(machine, "guard status").out;
    let out = |line: &str| typed(&machine, line).out;
    let resume = format!("To switch it on sooner: glance-guard resume {flag}");
    assert!(out("pause 1h").ends_with(&resume));
    let state = format!("guard state        : paused, 1h left. Run: glance-guard resume {flag}");
    assert!(status(&machine).contains(&state));
    let enable = format!("To switch it on: glance-guard enable {flag}");
    assert!(out("disable").ends_with(&enable));
    let already = format!("The guard is already disabled. {enable}");
    assert_eq!(out("disable"), already);
    let state = format!("guard state        : disabled. Run: glance-guard enable {flag}");
    assert!(status(&machine).contains(&state));
}

#[test]
fn a_pause_takes_only_its_four_lengths() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    for line in ["pause 2h", "pause 1H", "pause 60m", "pause 0"] {
        let answer = typed(&machine, line);
        assert_eq!(answer.status, FAILED, "{line}");
        assert!(answer.err.contains("Use 20m, 1h, 4h or 8h"), "{line}");
    }
    assert_eq!(
        typed(&machine, "pause").err,
        "glance-guard pause: missing <20m|1h|4h|8h>\nRun `glance-guard --help` to see the commands."
    );
    assert_eq!(Project::new(&machine, scratch.path()).switch(), Switch::On);
}

#[test]
fn time_left_is_rounded_up_to_the_minute() {
    for (ms, shown) in [
        (1, "1m"),
        (60_000, "1m"),
        (60_001, "2m"),
        (3_600_000, "1h"),
        (3_600_001, "1h 01m"),
        (28_800_000, "8h"),
    ] {
        assert_eq!(time_left(ms), shown, "{ms}");
    }
}

#[test]
fn the_grant_and_switch_off_commands_run_only_from_a_terminal() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let owners = COMMANDS
        .iter()
        .filter(|command| command.agent_refusal.is_some());
    let owners: Vec<&str> = owners.map(|command| command.name).collect();
    assert!(OWNER_ONLY_COMMANDS.iter().all(|name| owners.contains(name)));
    let grants = "grants an exemption from the guard's rules";
    let switches_off = "switches the guard off";
    for (line, does) in [
        ("allow-write a", grants),
        ("guard allow-host a.example", grants),
        ("allow-package npm:a", grants),
        ("approve-tool --session t", grants),
        ("pause 8h", switches_off),
        ("guard disable", switches_off),
    ] {
        let answer = piped(&machine, line);
        let name = line.trim_start_matches("guard ").split(' ').next();
        let name = name.expect("a command");
        let says = format!(
            "glance-guard {name} {does}, so it is only \
             allowed to run from your own terminal.\n\n\
             It was refused because its input is not a terminal. That happens when a \
             script, a pipe or an agent runs it.\n\n\
             Type the command yourself, in your own terminal."
        );
        assert_eq!(
            answer,
            Answer {
                status: REFUSED,
                ..Answer::failed(says)
            },
            "{line}"
        );
    }
    assert!(!std::path::Path::new(&machine.glance_home).exists());
    for line in [
        "guard status",
        "guard show",
        "guard config",
        "log",
        "--version",
        "resume",
        "enable",
        "revoke host a.example",
    ] {
        let answer = piped(&machine, line);
        assert_ne!(answer.status, REFUSED, "{line}: {}", answer.err);
    }
}

#[test]
fn status_says_a_left_over_glance_disable_is_ignored() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[("GLANCE_DISABLE", "1")]);
    let status = typed(&machine, "guard status").out;
    assert!(status.contains(
        "note               : GLANCE_DISABLE is set, and the guard ignores it.\n\
         \x20                    To switch the guard off, run glance-guard disable,\n\
         \x20                    or glance-guard pause <20m|1h|4h|8h>."
    ));
    assert!(status.contains("guard state        : active"));
}

#[test]
fn a_grant_is_saved_and_shown() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let answer = typed(&machine, "allow-host https://Files.Example.com/up?x");
    let project = std::path::Path::new(scratch.path()).file_name();
    let project = project.expect("a name").to_string_lossy();
    let allowed = format!("Allowed files.example.com for {project}.");
    assert_eq!(answer, Answer::done(allowed));
    let answer = typed(&machine, "guard allow-write notes/a.md");
    let file = machine::resolve(scratch.path(), "notes/a.md");
    assert_eq!(answer.status, 0, "{}", answer.err);
    assert!(
        answer
            .out
            .starts_with(&format!("Exempted {file} from D2 for this project.\n"))
    );
    let revoke = format!(
        "To take it back: glance-guard revoke path {}",
        install::quote(&file)
    );
    assert!(answer.out.ends_with(&revoke), "{}", answer.out);
    let shown = typed(&machine, "guard show").out;
    assert!(shown.contains("\n  files.example.com\n"), "{shown}");
    assert!(
        shown.contains(&format!("\nwrite exemptions (1):\n  {file}")),
        "{shown}"
    );
}

#[test]
fn an_exemption_is_revoked_as_guard_show_prints_it_and_others_stay() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let file = |name: &str| machine::resolve(scratch.path(), name);
    for line in [
        "allow-host A.example",
        "allow-host b.example",
        "allow-write a.md",
        "allow-write b.md",
    ] {
        assert_eq!(typed(&machine, line).status, 0, "{line}");
    }
    let project = || Project::new(&machine, scratch.path());
    for tool in ["mcp__x__y", "mcp__x__z"] {
        project().allow_tool(tool).expect("a grant");
    }
    for (name, kind) in [
        ("A.EXAMPLE", "host"),
        (&*file("a.md"), "path"),
        ("mcp__x__y", "tool"),
    ] {
        let answer = piped(&machine, &format!("revoke {kind} {name}"));
        let says = format!("Revoked the {kind} {name} for this project.");
        assert_eq!(answer, Answer::done(says));
        let again = piped(&machine, &format!("revoke {kind} {name}"));
        assert_eq!(again.status, FAILED, "{name}");
        let why = format!("The {kind} {name} is not allowed in this project, so");
        assert!(again.err.starts_with(&why), "{}", again.err);
    }
    let left = project();
    assert!(!left.allows_host("a.example") && left.allows_host("b.example"));
    assert_eq!(left.allowed_write_paths(), [file("b.md")]);
    assert_eq!(left.allowed_tools(), ["mcp__x__z"]);
}

#[test]
fn a_package_is_allowed_shown_and_revoked_by_its_source_and_name() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let show = || typed(&machine, "guard show").out;
    for name in ["lodash", "npm:lodash@4", "rpm:lodash", "npm:"] {
        let answer = typed(&machine, &format!("allow-package {name}"));
        assert_eq!(answer.status, FAILED, "{name}");
        let why = format!("Not a package: {name}\n");
        assert!(answer.err.starts_with(&why), "{}", answer.err);
    }
    let answer = typed(&machine, "allow-package pypi:My_Lib");
    assert_eq!(answer.status, 0, "{}", answer.err);
    assert!(
        answer
            .out
            .starts_with("Allowed pypi:my-lib, in any version, for this project."),
        "{}",
        answer.out
    );
    assert!(
        answer.out.ends_with("revoke package pypi:my-lib"),
        "{}",
        answer.out
    );
    let shown = show();
    assert!(
        shown.contains("\npackages (1):\n  pypi:my-lib\n"),
        "{shown}"
    );
    assert_eq!(
        piped(&machine, "revoke package pypi:My.Lib"),
        Answer::done("Revoked the package pypi:My.Lib for this project.".to_owned())
    );
    assert_eq!(typed(&machine, "revoke package lodash").status, FAILED);
    assert!(show().contains("\npackages (0)"), "{}", show());
}

#[test]
fn a_built_in_host_is_revoked_shown_and_allowed_again() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let show = |list: &str| {
        let shown = typed(&machine, "guard show --json").out;
        let shown: Value = serde_json::from_str(&shown).expect("JSON");
        shown["hosts"][list].clone()
    };
    assert_eq!(typed(&machine, "allow-host api.github.com").status, 0);
    assert_eq!(
        typed(&machine, "revoke host github.com"),
        Answer::done(
            "Revoked the host github.com for this project.\n\
             Still allowed under it: api.github.com"
                .to_owned()
        )
    );
    assert_eq!(show("revoked"), json!(["github.com"]));
    let built_in = show("built_in");
    assert!(
        !built_in
            .as_array()
            .expect("a list")
            .contains(&json!("github.com"))
    );
    let text = typed(&machine, "guard show").out;
    assert!(
        text.contains("\nrevoked hosts (1):\n  github.com\n"),
        "{text}"
    );
    assert_eq!(typed(&machine, "revoke host github.com").status, FAILED);
    assert_eq!(typed(&machine, "allow-host github.com").status, 0);
    assert_eq!(show("revoked"), json!([]));
}

#[test]
fn a_git_remote_is_revoked_even_as_an_alias_and_one_left_is_named() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let git = std::path::Path::new(scratch.path()).join(".git");
    std::fs::create_dir_all(&git).expect("a repository");
    std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").expect("a head");
    let remotes = "[remote \"a\"]\n\turl = git@github_work:o/r.git\n\
        [remote \"b\"]\n\turl = https://git.corp.example/o/r.git\n";
    std::fs::write(git.join("config"), remotes).expect("a config");
    // It also makes the home, whose owner has to own the repository.
    assert_eq!(typed(&machine, "allow-host corp.example").status, 0);
    assert_eq!(
        typed(&machine, "revoke host github_work"),
        Answer::done("Revoked the host github_work for this project.".to_owned())
    );
    assert_eq!(typed(&machine, "revoke host github_work").status, FAILED);
    assert_eq!(
        typed(&machine, "revoke host corp.example").out,
        "Revoked the host corp.example for this project.\n\
         Still allowed under it: git.corp.example"
    );
}

#[cfg(unix)]
#[test]
fn only_the_named_type_is_revoked_and_so_is_a_path_whose_link_changed() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    for line in ["allow-host notes.md", "allow-write notes.md"] {
        assert_eq!(typed(&machine, line).status, 0, "{line}");
    }
    let answer = typed(&machine, "revoke path notes.md");
    assert_eq!(answer.out, "Revoked the path notes.md for this project.");
    let project = Project::new(&machine, scratch.path());
    assert!(project.allowed_write_paths().is_empty() && project.allows_host("notes.md"));
    let path = machine::resolve(scratch.path(), "later.md");
    assert_eq!(typed(&machine, "allow-write later.md").status, 0);
    std::os::unix::fs::symlink(scratch.path(), &path).expect("a link");
    assert_eq!(typed(&machine, &format!("revoke path {path}")).status, 0);
}

#[test]
fn approving_a_tool_drops_its_baseline() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let project = || Project::new(&machine, scratch.path());
    let baseline = Baseline {
        hash: "h".to_owned(),
        server: "s".to_owned(),
    };
    for (line, allowed) in [("approve-tool t", 0), ("guard approve-tool t --session", 1)] {
        project().record_baseline("t", &baseline);
        let answer = typed(&machine, line);
        assert_eq!(answer.status, 0, "{}", answer.err);
        assert!(answer.out.starts_with("Approved t: "));
        assert_eq!(project().baseline("t"), None);
        assert_eq!(project().allowed_tools().len(), allowed);
    }
}

#[cfg(unix)]
#[test]
fn a_grant_that_could_not_be_saved_is_not_reported_as_given() {
    use std::os::unix::fs::PermissionsExt;
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let project = Project::new(&machine, scratch.path());
    let baseline = Baseline {
        hash: "h".to_owned(),
        server: "s".to_owned(),
    };
    project.record_baseline("t", &baseline);
    let lock = machine::resolve(project.state_dir(), "tools.lock.json");
    let set = |path: &str, mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(path, mode).expect("permissions");
    };
    set(&lock, 0o400);
    set(project.state_dir(), 0o500);
    for line in [
        "approve-tool t",
        "allow-host a.example",
        "allow-package npm:a",
        "allow-write a",
    ] {
        let answer = typed(&machine, line);
        assert_eq!((answer.status, answer.out.as_str()), (1, ""), "{line}");
        assert!(
            answer.err.starts_with("Could not save the change"),
            "{line}"
        );
    }
    set(project.state_dir(), 0o700);
}

#[test]
fn config_shows_the_settings_in_force_and_not_a_mistyped_one() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let file = machine::resolve(&machine.glance_home, "config.json");
    std::fs::create_dir_all(&machine.glance_home).expect("a directory");
    let set = json!({
        "d5_mode": "enforced",
        "detectors": { "d4_bulk_egress": false },
        "d2_agent_dir": { "memory": "allow", "settings": "ask_judge" },
        "d7_allowlist": ["my-kit"],
        "judge": {
            "enabled": false,
            "model": 5,
            "agent_state_tools": ["mcp__x__save"],
            "proxy": "http://me:hunter2@proxy.example",
        },
    });
    std::fs::write(&file, set.to_string()).expect("the settings");
    let answer = piped(&machine, "guard config --json");
    assert_eq!((answer.status, answer.err.as_str()), (0, ""));
    let shown: Value = serde_json::from_str(&answer.out).expect("JSON");
    assert_eq!(
        shown,
        json!({
            "config_file": file,
            "settings": {
                "detectors": {
                    "d1_rugpull": true,
                    "d2_selfwrite": true,
                    "d3_egress": true,
                    "d4_bulk_egress": false,
                    "d5_unowned_install": true,
                    "d6a_reach": true,
                    "d7_viral_installer": false,
                },
                "d2_agent_dir": {
                    "settings": "deny",
                    "hooks": "deny",
                    "instructions": "ask_judge",
                    "definitions": "deny",
                    "plugins": "deny",
                    "memory": "allow",
                    "other": "always_ask",
                },
                "d5_mode": "shadow",
                "d5_registry_check": true,
                "d7_allowlist": ["my-kit"],
                "judge": {
                    "enabled": false,
                    "model": Config::from_owner(&json!({})).judge.model,
                    "agent_state_tools": ["mcp__x__save"],
                },
                "fail_open_on_guard_error": true,
            },
        })
    );
    let text = typed(&machine, "guard config").out;
    for line in [
        &*format!("config file: {file}"),
        "detectors.d4_bulk_egress: false",
        "d2_agent_dir.memory: \"allow\"",
        "d5_mode: \"shadow\"",
        "d7_allowlist: [\"my-kit\"]",
    ] {
        assert!(text.lines().any(|shown| shown == line), "{line}: {text}");
    }
}

#[test]
fn an_empty_log_and_an_empty_trace_say_so() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    assert!(
        typed(&machine, "log")
            .out
            .starts_with("Nothing logged for this project.")
    );
    let hint = typed(&machine, "guard log --trace").out;
    assert!(hint.contains(r#"{"trace": true}"#) && hint.contains("GLANCE_TRACE=1"));
}

#[test]
fn show_prints_each_exemption_as_json_with_where_a_host_comes_from() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let git = std::path::Path::new(scratch.path()).join(".git");
    std::fs::create_dir_all(&git).expect("a repository");
    std::fs::write(git.join("HEAD"), "ref: refs/heads/main\n").expect("a head");
    let remote = "[remote \"a\"]\n\turl = https://git.example/o/r.git\n";
    std::fs::write(git.join("config"), remote).expect("a config");
    let shown = || {
        let answer = typed(&machine, "guard show --json");
        assert_eq!((answer.status, answer.err.as_str()), (0, ""));
        serde_json::from_str::<Value>(&answer.out).expect("JSON")
    };
    let before = shown();
    assert_eq!(before["hosts"]["granted"], json!([]));
    for line in ["allow-host b.example", "allow-host a.example"] {
        assert_eq!(typed(&machine, line).status, 0, "{line}");
    }
    assert_eq!(typed(&machine, "allow-write notes/a.md").status, 0);
    let mut project = Project::new(&machine, scratch.path());
    project.allow_tool("mcp__x__y").expect("a grant");
    project.allow_package("npm:a").expect("a grant");
    assert_eq!(
        shown(),
        json!({
            "project_state_dir": project.state_dir(),
            "hosts": {
                "built_in": before["hosts"]["built_in"],
                "git_remotes": ["git.example"],
                "granted": ["a.example", "b.example"],
                "revoked": [],
            },
            "write_paths": [machine::resolve(scratch.path(), "notes/a.md")],
            "packages": ["npm:a"],
            "tools": ["mcp__x__y"],
        })
    );
    let built_in = before["hosts"]["built_in"].as_array().expect("a list");
    assert!(built_in.contains(&json!("github.com")));
}

#[test]
fn a_command_in_a_deleted_directory_fails() {
    let scratch = Scratch::new();
    let mut machine = machine(&scratch, &[]);
    machine.process_dir = String::new();
    assert_eq!(typed(&machine, "allow-host a.example").status, FAILED);
}

#[test]
fn status_says_when_the_hook_time_limit_is_not_the_one_set() {
    let limit = |raw| time_limit(&Config::from_owner(&raw));
    assert_eq!(limit(json!({})), "8 s");
    assert_eq!(limit(json!({ "hook_timeout_ms": 9500 })), "9.5 s");
    assert_eq!(
        limit(json!({ "hook_timeout_ms": 1 })),
        "8 s (hook_timeout_ms: 1, raised to what the checks that are on need)"
    );
    assert_eq!(
        limit(json!({ "hook_timeout_ms": 60_000 })),
        "14 s (hook_timeout_ms: 60000, lowered to end before the harness stops the hook)"
    );
    assert_eq!(
        limit(json!({ "hook_timeout_ms": "1" })),
        "8 s (hook_timeout_ms: \"1\", is not a number of milliseconds, so it was ignored)"
    );
}
