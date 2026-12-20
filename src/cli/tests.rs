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

fn typed(machine: &Machine, line: &str) -> Answer {
    let args: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
    execute(&args, machine, false)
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
        .filter(|command| command.owner_only.is_none())
        .map(|command| command.name)
        .collect();
    assert_eq!(reads, ["status", "show", "log", "scan"]);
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
        assert_eq!(answer.err.contains(GRANTS), refused);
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
    let machine = machine(&scratch, &[]);
    let state = |machine: &Machine| {
        let status = typed(machine, "guard status").out;
        let line = status.lines().find(|line| line.starts_with("guard state"));
        let line = line.expect("a state line");
        line.split_once(": ").expect("a label").1.to_owned()
    };
    let at = |ms: i64| {
        let (home, dir) = (machine.home.clone(), machine.process_dir.clone());
        Machine::new(home, dir, None, machine.env.clone(), machine.now_ms + ms)
    };
    let out = |line: &str| {
        let answer = typed(&machine, line);
        assert_eq!((answer.status, answer.err.as_str()), (0, ""), "{line}");
        answer.out
    };
    assert_eq!(state(&machine), "active");
    assert_eq!(out("resume"), "The guard is already on.");
    assert_eq!(
        out("pause 4h"),
        "The guard is paused for 4h, and switches itself back on after that.\n\
         To switch it on sooner: glance-guard resume"
    );
    assert_eq!(state(&machine), "paused, 4h left. Run: glance-guard resume");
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
    assert_eq!(state(&machine), "disabled. Run: glance-guard enable");
    assert_eq!(out("resume"), "The guard is on again.");
    out("disable");
    assert_eq!(
        out("pause 20m"),
        "The guard was disabled. It is now paused for 20m, and switches itself back on after \
         that.\nTo switch it on sooner: glance-guard resume"
    );
    assert_eq!(
        state(&machine),
        "paused, 20m left. Run: glance-guard resume"
    );
    assert_eq!(out("enable"), "The guard is on again.");
    assert_eq!(out("enable"), "The guard is already on.");
}

#[test]
fn a_shorter_pause_says_it_replaces_the_longer_one() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[]);
    let (home, dir) = (machine.home.clone(), machine.process_dir.clone());
    let later = Machine::new(
        home,
        dir,
        None,
        machine.env.clone(),
        machine.now_ms + 3_600_000,
    );
    assert_eq!(typed(&machine, "pause 4h").status, 0);
    assert_eq!(
        typed(&later, "pause 1h").out,
        "The guard was paused with 3h left. It is now paused for 1h, and switches itself \
         back on after that.\nTo switch it on sooner: glance-guard resume"
    );
    let status = typed(&later, "guard status").out;
    assert!(
        status.contains("guard state    : paused, 1h left."),
        "{status}"
    );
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
fn status_says_a_left_over_glance_disable_is_ignored() {
    let scratch = Scratch::new();
    let machine = machine(&scratch, &[("GLANCE_DISABLE", "1")]);
    let status = typed(&machine, "guard status").out;
    assert!(status.contains(
        "note           : GLANCE_DISABLE is set, and the guard ignores it. To switch the guard \
         off, run glance-guard pause <20m|1h|4h|8h> or glance-guard disable."
    ));
    assert!(status.contains("guard state    : active"));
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
    assert!(
        typed(&machine, "guard log --trace")
            .out
            .contains("GLANCE_TRACE=1")
    );
}

#[test]
fn a_command_in_a_deleted_directory_fails() {
    let scratch = Scratch::new();
    let mut machine = machine(&scratch, &[]);
    machine.process_dir = String::new();
    assert_eq!(typed(&machine, "allow-host a.example").status, FAILED);
}
