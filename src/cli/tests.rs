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
    for command in &COMMANDS {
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
fn the_state_dir_is_taken_from_anywhere_before_a_double_dash() {
    let take = |line: &str| {
        let args = line.split_whitespace().map(str::to_owned).collect();
        take_state_dir(args)
    };
    let words = |line: &str| {
        line.split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    for line in [
        "--state-dir s log -n 5",
        "log --state-dir s -n 5",
        "log -n 5 --state-dir=s",
        "log --state-dir=t -n 5 --state-dir s",
    ] {
        let found = take(line).expect("a state dir");
        assert_eq!(found, (Some("s".to_owned()), words("log -n 5")), "{line}");
    }
    let found = take("allow-write -- --state-dir s").expect("no state dir");
    assert_eq!(found, (None, words("allow-write -- --state-dir s")));
    for line in [
        "log --state-dir",
        "log --state-dir=",
        "log --state-dir --json",
    ] {
        let wrong = take(line).expect_err("a missing path");
        assert!(wrong.starts_with("--state-dir needs <path>\n"), "{line}");
    }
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
    assert_eq!(state_dir(&machine), format!("state dir      : {home}"));
    let moved = machine.with_state_dir("test-state", StateDirFrom::Flag);
    let dir = machine::resolve(scratch.path(), "test-state");
    assert_eq!(
        state_dir(&moved),
        format!("state dir      : {dir} (from --state-dir)")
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
        "state dir      : {} (from the installed hook)",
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
    assert!(out.contains("hook installed : true"), "{out}");
}

/// With several guard hooks the commands use the first one's folder, and status says they differ.
#[test]
fn status_warns_when_the_guards_hooks_name_different_state_dirs() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let settings = path("claude");
    let warning = "hook commands  : several guard hooks with different --state-dir; grants go \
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
        line("hook command"),
        "hook command   : has --stat-dir, which the hook does not take; every call will be \
         blocked. Run glance-guard guard install, which puts the state back in ~/.glance."
    );
    assert_eq!(
        line("guard running"),
        "guard running  : NO. Claude Code blocks every tool call: see hook command."
    );
    assert_eq!(status.status, NOT_RUNNING);
    let home = &machine.glance_home;
    assert_eq!(
        line("state dir"),
        format!("state dir      : {home} (the hook command is broken)")
    );
    // A folder the broken command names is kept, quoted for the shell.
    hook_in(&settings, "settings.json", "--state-dir '/my state' --wat");
    let status = typed(&machine, "guard status");
    let hint = "hook command   : has --wat, which the hook does not take; every call will be \
                blocked. Run glance-guard guard install --state-dir \"/my state\", which keeps \
                the state where it is.";
    assert!(status.out.contains(hint), "{}", status.out);
    let label = format!("state dir      : {home} (the hook command is broken; it names /my state)");
    assert!(status.out.contains(&label), "{}", status.out);
    // Without the problem, there is no such line.
    hook_in(&settings, "settings.json", "--state-dir /x");
    let status = typed(&machine, "guard status");
    assert!(!status.out.contains("hook command"), "{}", status.out);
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
        broken_hook_note(&plain),
        Some(format!(
            "State dir: {home}, as the old hook command had --stat-dir, which the hook does \
             not take.\n"
        ))
    );
    hook_in(&settings, "settings.json", "--state-dir /x --wat");
    assert_eq!(
        broken_hook_note(&plain),
        Some(format!(
            "State dir: {home}, as the old hook command had --wat, which the hook does not \
             take.\nTo keep the old hook's folder instead, run: glance-guard guard install \
             --state-dir /x\n"
        ))
    );
    hook_in(&settings, "settings.json", "--state-dir /x");
    assert_eq!(broken_hook_note(&plain), None);
    let flag = machine(&scratch, &[]).with_state_dir("y", StateDirFrom::Flag);
    hook_in(&settings, "settings.json", "--wat");
    assert_eq!(broken_hook_note(&flag), None);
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
    assert_eq!(reads, ["status", "show", "log", "scan"]);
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
        assert_eq!(answer.err.contains(GRANTS), refused);
    }
}

#[test]
fn the_grant_commands_run_only_from_a_terminal() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let owners = COMMANDS
        .iter()
        .filter(|command| command.agent_refusal.is_some());
    let owners: Vec<&str> = owners.map(|command| command.name).collect();
    assert!(GRANT_COMMANDS.iter().all(|name| owners.contains(name)));
    for line in [
        "allow-write a",
        "guard allow-host a.example",
        "approve-tool --session t",
    ] {
        let answer = piped(&machine, line);
        let name = line.trim_start_matches("guard ").split(' ').next();
        let name = name.expect("a command");
        let says = format!(
            "glance-guard {name} grants an exemption from the guard's rules, so it is only \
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
    for line in ["guard status", "guard show", "log", "--version"] {
        let answer = piped(&machine, line);
        assert_ne!(answer.status, REFUSED, "{line}: {}", answer.err);
    }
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
    let shown = typed(&machine, "guard show").out;
    assert!(shown.contains("\n  files.example.com\n"), "{shown}");
    assert!(
        shown.contains(&format!("\nwrite exemptions (1):\n  {file}")),
        "{shown}"
    );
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
    for line in ["approve-tool t", "allow-host a.example", "allow-write a"] {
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
fn a_command_in_a_deleted_directory_fails() {
    let scratch = Scratch::new();
    let mut machine = machine(&scratch, &[]);
    machine.process_dir = String::new();
    assert_eq!(typed(&machine, "allow-host a.example").status, FAILED);
}

#[test]
fn status_says_when_the_hook_time_limit_is_not_the_one_set() {
    let limit = |raw| time_limit(&Config::from_owner(&raw));
    assert_eq!(limit(json!({})), "9 s");
    assert_eq!(limit(json!({ "hook_timeout_ms": 9500 })), "9.5 s");
    assert_eq!(
        limit(json!({ "hook_timeout_ms": 1 })),
        "9 s (hook_timeout_ms: 1, raised to what the checks that are on need)"
    );
    assert_eq!(
        limit(json!({ "hook_timeout_ms": 60_000 })),
        "14 s (hook_timeout_ms: 60000, lowered to end before Claude Code stops the hook)"
    );
    assert_eq!(
        limit(json!({ "hook_timeout_ms": "1" })),
        "9 s (hook_timeout_ms: \"1\", is not a number of milliseconds, so it was ignored)"
    );
}
