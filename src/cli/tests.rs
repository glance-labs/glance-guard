use super::*;
use crate::project::Baseline;
use crate::tests::Scratch;

fn machine(scratch: &Scratch, env: &[(&str, &str)]) -> Machine {
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let mut env: Vec<(String, String)> = env
        .iter()
        .map(|(key, value)| (key.to_string(), value.to_string()))
        .collect();
    env.push(("GLANCE_HOME".to_owned(), path("glance")));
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
            "glance-guard {name} changes what the guard lets through, so it only runs from \
             your own terminal.\n\n\
             Its input here is not a terminal, as when a script, a pipe or an agent runs it.\n\n\
             Type it in your own terminal."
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
