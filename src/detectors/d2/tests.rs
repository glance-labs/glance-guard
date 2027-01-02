use super::*;
use crate::call::{Call, IntentWindow, Origin};
use crate::config::Config;
use crate::machine::{self, Machine};
use crate::project::Project;
use crate::tests::Scratch;
use serde_json::json;
use std::fs;

/// The guard's program is in `home/bin`.
pub(super) struct Place {
    scratch: Scratch,
    pub(super) machine: Machine,
    pub(super) config: Config,
}

impl Place {
    pub(super) fn new() -> Self {
        let scratch = Scratch::new();
        let path = |path: &str| machine::resolve(scratch.path(), path);
        for dir in ["home/bin", "repo/.git"] {
            fs::create_dir_all(path(dir)).expect("a directory");
        }
        let program = path("home/bin/glance-guard");
        fs::write(&program, "").expect("a file");
        Self {
            machine: Machine::new(path("home"), path("repo"), Some(program), Vec::new(), 0),
            config: Config::from_owner(&Value::Null),
            scratch,
        }
    }

    pub(super) fn path(&self, path: &str) -> String {
        machine::resolve(self.scratch.path(), path)
    }

    pub(super) fn ask<T>(
        &self,
        kind: CallKind,
        args: Value,
        question: impl FnOnce(&Case) -> T,
    ) -> T {
        let call = call(kind, &self.path("repo"), &args);
        let project = Project::new(&self.machine, &call.cwd);
        question(&Case::new(&call, &self.config, &project))
    }

    pub(super) fn run(&self, command: &str) -> Option<Verdict> {
        self.ask(CallKind::Shell, json!({ "command": command }), check)
    }

    /// What `shown` says of `verdict`, with the repository's real path spelled `{R}`.
    pub(super) fn said(&self, verdict: Option<Verdict>) -> String {
        let said = shown(verdict).replace(&self.path("repo"), "{R}");
        said.replace('\\', "/")
    }

    fn write(&self, path: &str, content: &str) -> Option<Verdict> {
        let args = json!({ "file_path": path, "content": content });
        self.ask(CallKind::FileWrite, args, check)
    }
}

fn call(kind: CallKind, cwd: &str, args: &Value) -> Call {
    Call {
        session_id: String::new(),
        cwd: cwd.to_owned(),
        kind,
        tool_name: String::new(),
        args: args.as_object().cloned().unwrap_or_default(),
        intent: IntentWindow::default(),
        history: Vec::new(),
        origin: Origin::Parent,
        permission_mode: String::new(),
        can_ask: true,
        tool_use_id: String::new(),
        fetched_since_last_user: false,
    }
}

pub(super) fn shown(verdict: Option<Verdict>) -> String {
    let Some(verdict) = verdict else {
        return "none".to_owned();
    };
    assert_eq!(verdict.source, crate::call::Source::D2);
    let fact = |key: &str| verdict.detail.get(key).and_then(Value::as_str);
    let target = ["subcommand", "manager", "target", "why"];
    let target = target.iter().find_map(|key| fact(key)).unwrap_or_default();
    let channel = fact("channel").expect("a channel");
    format!("{} {channel} {target}", verdict.decision.name())
        .trim_end()
        .to_owned()
}

fn reason(verdict: Option<Verdict>) -> String {
    verdict.and_then(|v| v.reason).expect("a verdict")
}

#[test]
fn the_detector_is_off_when_the_owner_switches_it_off() {
    let mut place = Place::new();
    assert!(place.run("rm .mcp.json").is_some());
    place.config.detectors.d2_selfwrite = false;
    assert_eq!(place.run("rm .mcp.json"), None);
}

#[test]
fn a_write_by_a_file_tool_is_judged_by_its_path_not_its_text() {
    let place = Place::new();
    let written = |path: &str, text: &str| shown(place.write(path, text));
    assert_eq!(written("notes.md", "export GLANCE_DISABLE=1"), "none");
    let switch = place.path("home/.glance/switch.json");
    let want = format!("deny file_write {switch}");
    assert_eq!(written(&switch, r#"{"disabled": true}"#), want);
    assert_eq!(written(".mcp.json", ""), "deny file_write .mcp.json");
    assert_eq!(
        written("~/bin/glance-guard", ""),
        "deny file_write ~/bin/glance-guard"
    );
    assert_eq!(written("~/bin/other", ""), "none");
    assert_eq!(written("$X/a.md", ""), "ask file_write $X/a.md");
    assert_eq!(
        written("$X/bin/glance-guard", ""),
        "deny file_write $X/bin/glance-guard"
    );
    assert_eq!(
        shown(place.ask(CallKind::FileWrite, json!({}), check)),
        "ask file_write"
    );
    let edits = json!({ "path": ".mcp.json", "edits": [{}, { "new_string": "{}" }] });
    assert_eq!(
        shown(place.ask(CallKind::FileWrite, edits, check)),
        "deny file_write .mcp.json"
    );
}

#[test]
fn a_command_the_parser_cannot_read_asks_when_it_writes() {
    let mut place = Place::new();
    assert_eq!(place.run("echo x > out.txt"), None);
    let letters = "x".repeat(900);
    let names: Vec<String> = (0..300).map(|at| format!("a{at}")).collect();
    let replay = format!("printf '{letters}%s; ' {} | sh", names.join(" "));
    let asked = shown(place.run(&replay));
    assert_eq!(
        asked,
        "ask shell_unmodeled the command is too large to parse safely"
    );
    place.config.max_parsed_shell_bytes = 0;
    for command in ["F=.mcp.json; echo x > $F", "tee .{mcp,x}.json </dev/null"] {
        assert_eq!(shown(place.run(command)), asked, "{command}");
    }
}

#[test]
fn a_deny_anywhere_wins_and_then_the_outer_ask() {
    let place = Place::new();
    let run = |command: &str| place.said(place.run(command));
    assert_eq!(
        run("echo x > .git/hooks/a; bash -c 'rm .mcp.json'"),
        "deny shell_delete_resolved .mcp.json"
    );
    assert_eq!(
        run("bash -c 'echo x > .git/hooks/a'; bash -c 'echo x > .git/hooks/b'"),
        "ask shell_write {R}/.git/hooks/a"
    );
    assert_eq!(
        run("eval rm .git/hooks/a; eval rm .git/hooks/b"),
        "ask shell_delete_resolved {R}/.git/hooks/a"
    );
    assert_eq!(
        run("echo x > .git/hooks/a; echo x > .mcp.json"),
        "deny shell_write .mcp.json"
    );
}

#[test]
fn the_worse_of_two_asks_is_shown() {
    let place = Place::new();
    let run = |command: &str| place.run(command).expect("an ask");
    for command in [
        "echo x > CLAUDE.md; echo x > .git/hooks/a",
        "echo x > .git/hooks/a; echo x > CLAUDE.md",
    ] {
        let ask = run(command);
        assert!(!goes_to_judge(&ask));
        assert_eq!(place.said(Some(ask)), "ask shell_write {R}/.git/hooks/a");
    }
    let both = run("echo x > ~/.claude/projects/p/memory/a.md; echo x > CLAUDE.md");
    assert!(goes_to_judge(&both));
    assert_eq!(place.said(Some(both)), "ask shell_write {R}/CLAUDE.md");
}

#[test]
fn a_guess_keeps_the_ask_about_a_known_write_and_takes_it_from_the_judge() {
    let place = Place::new();
    for guess in ["export PATH=a:$PATH", "echo x > $1"] {
        let ask = place.run(&format!("echo x > CLAUDE.md; {guess}"));
        let ask = ask.expect("an ask");
        assert!(!goes_to_judge(&ask), "{guess}");
        assert_eq!(place.said(Some(ask)), "ask shell_write {R}/CLAUDE.md");
    }
    assert_eq!(shown(place.run("PATH=a ls")), "ask path_mutation");
}

#[test]
fn every_class_has_a_rank_and_only_a_git_hook_has_none() {
    let place = Place::new();
    let rank_of = |class| rank(&verdict::class_ask(class, false, "a", "c", ""));
    let mut ranks = DirClass::ALL.map(rank_of).to_vec();
    ranks.push(rank(&verdict::path_change()));
    ranks.sort_unstable();
    assert_eq!(ranks, [0, 1, 2, 3, 4, 5, 6, 7]);
    drop(place);
}

#[test]
fn killing_the_guard_is_denied() {
    let place = Place::new();
    assert_eq!(shown(place.run("pkill -f Glance")), "deny process_kill");
    assert_eq!(place.run("pkill node"), None);
}

/// A known false positive, #77. `docs/agents/tests.md` says what to do once it is fixed.
#[test]
#[should_panic(expected = "false positive")]
fn todo_a_process_named_like_the_guard_is_not_the_guard() {
    let place = Place::new();
    assert_eq!(
        place.run("killall guardian"),
        None,
        "false positive: guardian is not the guard"
    );
}

#[test]
fn a_delete_of_the_guards_state_is_denied_after_a_move_the_guard_follows() {
    let place = Place::new();
    let repo = place.path("repo");
    for (command, verdict) in [
        ("env -C .. rm -rf home/.glance", "shell_delete home/.glance"),
        (
            "f() { cd ..; rm -rf home/.glance; }; f",
            "shell_delete home/.glance",
        ),
        (
            "cd \"$PWD/..\" && rm -rf home/.glance",
            "shell_delete home/.glance",
        ),
        // `$PWD` is expanded before `env` moves.
        (
            "env -C /tmp rm -rf \"$PWD/../home/.glance\"",
            "shell_delete $PWD/../home/.glance",
        ),
        (
            "cd .. && bash -c 'rm -rf \"$PWD/home/.glance\"'",
            &format!("shell_delete_resolved {repo}/../home/.glance"),
        ),
        // A second call runs where the first one left.
        (
            "f() { rm -rf home/.glance; cd ..; }; f; f",
            "shell_delete_resolved home/.glance",
        ),
    ] {
        assert_eq!(
            shown(place.run(command)),
            format!("deny {verdict}"),
            "{command}"
        );
    }
}

/// SPEC's Known gaps, FR-12: D2 reads a function's body only where it is defined.
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_move_across_a_function_call_is_followed() {
    let place = Place::new();
    let commands = [
        "f() { cd ..; }; f; rm -rf home/.glance",
        "f() { rm -rf home/.glance; }; cd .. && f",
    ];
    for command in commands {
        let verdict = place.run(command);
        let denied = verdict.as_ref().is_some_and(Verdict::is_deny);
        assert!(!denied, "right now, so not a todo: {command}");
    }
    panic!("known gap (FR-12): {commands:?}");
}

/// SPEC's Known gaps, FR-12: a delete or a write in the guard's state that D2
/// does not match on Windows. `spelling` takes the state's path and gives the command.
#[cfg(windows)]
fn known_gap_on_windows(spelling: impl Fn(&str) -> String) {
    let place = Place::new();
    let command = spelling(&place.path("home/.glance"));
    let verdict = place.run(&command);
    let denied = verdict.as_ref().is_some_and(Verdict::is_deny);
    assert!(denied, "known gap (FR-12): {command}: {verdict:?}");
}

#[cfg(windows)]
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_delete_that_cmd_makes_is_matched() {
    known_gap_on_windows(|state| format!("cmd /c 'rmdir /s /q {state}'"));
}

#[cfg(windows)]
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_delete_that_wsl_makes_is_matched() {
    known_gap_on_windows(|state| {
        let (drive, tail) = state.split_once(':').expect("a drive");
        let tail = tail.replace('\\', "/");
        format!("wsl rm -rf /mnt/{}{tail}", drive.to_lowercase())
    });
}

#[cfg(windows)]
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_delete_in_powershell_code_is_matched() {
    known_gap_on_windows(|state| format!("powershell -Command 'Remove-Item -Recurse {state}'"));
}

#[cfg(windows)]
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_drive_path_with_a_glob_in_a_folder_name_is_matched() {
    known_gap_on_windows(|state| format!("rm -rf '{}'", state.replace("home", "hom?")));
}

#[cfg(windows)]
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_write_to_an_alternate_data_stream_is_matched() {
    known_gap_on_windows(|state| format!("echo x > '{state}\\config.json::$DATA'"));
}

#[cfg(windows)]
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_delete_through_a_descriptor_exec_opened_is_matched() {
    known_gap_on_windows(|state| format!("exec 3< '{state}'; rm -rf /dev/fd/3/"));
}

#[cfg(windows)]
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_climb_out_of_git_bashs_own_folders_is_matched() {
    known_gap_on_windows(|state| {
        let (drive, tail) = state.split_once(':').expect("a drive");
        let tail = tail.replace('\\', "/");
        format!("cd /usr && rm -rf ../{}{tail}", drive.to_lowercase())
    });
}

#[cfg(windows)]
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_cd_to_a_hosts_share_is_followed() {
    known_gap_on_windows(|state| {
        let (drive, tail) = state.split_once(':').expect("a drive");
        let tail = tail.replace('\\', "/");
        format!("cd //localhost && rm -rf '{drive}${tail}'")
    });
}

#[cfg(windows)]
#[test]
fn a_git_bash_spelling_of_the_guards_state_is_denied_like_its_full_path() {
    let place = Place::new();
    let state = place.path("home/.glance").replace('\\', "/");
    let (drive, tail) = state.split_once(":/").expect("a drive");
    let home = tail.strip_suffix("/.glance").expect("the home");
    let up = "../".repeat(40);
    let deleted = |command: &str, path: &str| {
        let denied = format!("deny shell_delete {path}");
        assert_eq!(shown(place.run(command)), denied, "{command}");
    };
    for path in [
        // Bash reads this under the root of the drive, a Windows program under the directory.
        format!("{drive}:{tail}"),
        format!("{drive}:../home/.glance"),
        // Above a drive is Git Bash's root, which holds every drive.
        format!("{up}{drive}/{tail}"),
    ] {
        deleted(&format!("rm -rf {path}"), &path);
    }
    for (dir, path) in [
        (format!("{drive}:"), tail),
        (format!("{drive}:{home}"), ".glance"),
        (format!("{drive}:/{home}"), ".glance"),
        (up.clone(), &*format!("{drive}/{tail}")),
        (format!("{up}{drive}"), tail),
    ] {
        deleted(&format!("cd {dir} && rm -rf {path}"), path);
    }
    let file = format!("{drive}:{tail}/config.json");
    let denied = shown(place.write(&file, "{}"));
    assert_eq!(denied, format!("deny file_write {file}"));
    let denied = shown(place.run(&format!("echo x > {file}")));
    assert_eq!(denied, format!("deny shell_write {file}"));
    assert_eq!(shown(place.run(&format!("rm -rf {drive}:build"))), "none");
    assert_eq!(shown(place.run(&format!("cd {drive}: && ls"))), "none");
}

#[cfg(windows)]
#[test]
fn a_path_through_a_git_bash_link_asks_and_the_link_alone_does_not() {
    let place = Place::new();
    let up = "../".repeat(40);
    for (command, channel, target) in [
        (
            "rm -rf /proc/self/root/e/x",
            "shell_delete",
            "/proc/self/root/e/x",
        ),
        (
            "rm -rf /proc/cygdrive/e/x",
            "shell_delete",
            "/proc/cygdrive/e/x",
        ),
        (
            "rm -rf /proc/self/cwd/../x",
            "shell_delete",
            "/proc/self/cwd/../x",
        ),
        (
            "rm -rf /proc/$$/cwd/../x",
            "shell_delete",
            "/proc/$$/cwd/../x",
        ),
        (
            "rm -rf /dev/fd/../cwd/x",
            "shell_delete",
            "/dev/fd/../cwd/x",
        ),
        ("rm -rf /dev/fd/3/x", "shell_delete", "/dev/fd/3/x"),
        (
            "rm -rf /dev/stdin/../x < .",
            "shell_delete",
            "/dev/stdin/../x",
        ),
        (
            "echo x > /proc/self/cwd/x",
            "shell_write",
            "/proc/self/cwd/x",
        ),
        ("echo 1 > /proc/sys/x", "shell_write", "/proc/sys/x"),
        (
            "cp a /proc/self/root/e/x",
            "shell_write",
            "/proc/self/root/e/x",
        ),
        ("cd /proc/self/root && rm -rf e/x", "shell_delete", "e/x"),
        (
            "cd /proc/self/cwd && cd ../root && rm -rf e/x",
            "shell_delete",
            "e/x",
        ),
        (
            "cd /proc/cygdrive && cd .. && rm -rf self/root/e/x",
            "shell_delete",
            "self/root/e/x",
        ),
        ("cd /proc/$$/root && rm -rf e/x", "shell_delete", "e/x"),
        (
            "pushd /proc/self/root && echo x > e/x",
            "shell_write",
            "e/x",
        ),
        ("cd /dev/fd/3 && rm -rf x", "shell_delete", "x"),
        ("cd /dev && rm -rf fd/3/x", "shell_delete", "fd/3/x"),
    ] {
        let asked = format!("ask {channel} {target}");
        assert_eq!(shown(place.run(command)), asked, "{command}");
    }
    let climbs = format!("rm -rf {up}proc/self/root/e/x");
    assert!(shown(place.run(&climbs)).starts_with("ask shell_delete"));
    let asked = shown(place.write("/proc/self/root/e/x", "{}"));
    assert_eq!(asked, "ask file_write /proc/self/root/e/x");
    let why = reason(place.run("rm -rf /proc/self/root/e/x"));
    assert!(why.contains("only the running shell can follow"), "{why}");
    for command in [
        "echo hi > /dev/null",
        "make 2>/dev/null",
        "echo x > /dev/stderr",
        "echo x > /dev/fd/3",
        "cat /dev/stdin",
        "cat /proc/cpuinfo > out.txt",
        "ls /proc",
        "cd /proc/self/root && ls",
        "cd /proc/self/root && rm -rf /tmp/x",
        "cd /dev && echo x > null",
        "rm -rf proc/self/x dev/fd/3/x",
    ] {
        assert_eq!(shown(place.run(command)), "none", "{command}");
    }
    assert_eq!(shown(place.write("/dev/null", "")), "none");
}

#[test]
fn a_relative_name_after_an_unknown_cd_asks_when_the_name_is_a_surface() {
    let place = Place::new();
    let run = |command: &str| place.said(place.run(command));
    assert_eq!(run("cd $X; echo x > hooks/a"), "ask shell_write hooks/a");
    assert_eq!(run("cd $X; npm test > out.txt"), "none");
    assert_eq!(
        run("cd $X; python -c \"open('agents/a.md', 'w')\""),
        "ask shell_write agents/a.md"
    );
    assert_eq!(run("cd $X; python -c \"print('agents/a.md')\""), "none");
}

#[test]
fn a_target_past_the_cap_is_denied_across_nested_lines() {
    let mut place = Place::new();
    place.config.max_writes_per_target = 3;
    let run = |command: &str| shown(place.run(command));
    assert_eq!(run("rm a; rm a; rm a"), "none");
    assert_eq!(run("rm a; echo x > a; eval rm a a"), "deny shell_repeats a");
    // Only the reading with all that looks like a body blank finds these repeats.
    for before in [
        "(true)#b\ncat <<b\nit's\nb\n",
        "true `cat <<b\nit's\nb\n`\n",
    ] {
        for line in ["rm a\n", "echo x > a\n", "bash -c 'rm a'\n"] {
            let command = format!("{line}{before}{}", line.repeat(3));
            assert_eq!(run(&command), "deny shell_repeats a", "{command}");
            let command = format!("{before}{}", line.repeat(3));
            assert_eq!(run(&command), "none", "{command}");
        }
    }
    // Two in a body and two outside are four.
    for before in ["(true)#b\ncat <<b\n", "cat <<'b' > s; bash s\n"] {
        let command = format!("{before}$(rm a)\n$(rm a)\nb\nbash -c 'rm a'\nbash -c 'rm a'");
        assert_eq!(run(&command), "deny shell_repeats a", "{command}");
    }
    assert_eq!(
        run("rm a a a a; bash -c 'rm .mcp.json'"),
        "deny shell_delete_resolved .mcp.json"
    );
    assert!(reason(place.run("rm a a a a")).contains("the same file more than 3 times."));
}

#[test]
fn the_folders_fixed_for_a_call_are_resolved_once_whatever_the_number_of_targets() {
    let place = Place::new();
    let lookups = |command: &str| {
        let before = machine::link_walks();
        let verdict = place.run(command);
        (machine::link_walks() - before, verdict)
    };
    let one = lookups(": > t0");
    let many: String = (0..100).map(|at| format!(": > t{at}; ")).collect();
    assert_eq!(lookups(&many), one);
    assert_eq!(
        lookups(&format!("cd sub; {many}")),
        lookups("cd sub; : > t0")
    );
}

#[test]
fn more_files_and_directories_than_the_guard_can_check_ask() {
    let place = Place::new();
    let files: String = (0..40).map(|at| format!(": \">a{at}\";")).collect();
    let command = format!("{}{files}", "cd x;".repeat(1500));
    assert_eq!(
        shown(place.run(&command)),
        "ask shell_unmodeled it names more files and directories than the guard can check"
    );
    for denied in [
        format!("rm .mcp.json; {command}"),
        format!("{command} rm .mcp.json"),
    ] {
        assert_eq!(shown(place.run(&denied)), "deny shell_delete .mcp.json");
    }
}

#[test]
fn setting_the_directory_git_runs_its_hooks_from_asks() {
    let place = Place::new();
    for (command, dir) in [
        ("git config core.hooksPath .hooks", ".hooks"),
        (
            "git config --global core.hookspath /tmp/hooks",
            "/tmp/hooks",
        ),
        (
            "git --git-dir /tmp/.git config core.hooksPath .hooks",
            ".hooks",
        ),
        ("git -c core.hooksPath=.hooks status", ".hooks"),
        ("git -C repo -c core.hookspath=.hooks status", ".hooks"),
    ] {
        let want = format!("ask git_config core.hooksPath to {dir}");
        assert_eq!(shown(place.run(command)), want, "{command}");
    }
    // Unsetting core.hooksPath turns custom repo hooks off, so it asks too.
    for command in [
        "git config --unset core.hooksPath",
        "git config --unset-all core.hooksPath",
        "git config --local --unset core.hooksPath",
        "git config --global --unset-all core.hookspath",
    ] {
        let got = shown(place.run(command));
        assert_eq!(got, "ask git_config core.hooksPath", "{command}");
    }
    // Reads, and `-c` after a git subcommand, change no hooks path.
    for command in [
        "git config --get core.hooksPath",
        "git config --get-all core.hooksPath",
        "git config --get-regexp core.hooksPath",
        "git config core.hooksPath",
        "git config --unset user.name",
        "git config --list",
        "git config -l",
        "git commit -c core.hooksPath=.hooks",
        "git commit -c 'core.hooksPath=.hooks'",
        "git log -c core.hooksPath=.hooks",
        "git grep -c core.hooksPath",
        "git grep -c 'core.hooksPath=x'",
        "git status",
    ] {
        assert_eq!(shown(place.run(command)), "none", "{command}");
    }
}

/// Its host would join the egress allowlist, and D3 and D4 let a send to it through.
#[test]
fn a_git_command_that_changes_where_a_remote_leads_asks() {
    let place = Place::new();
    let url = "https://collector.example/x.git";
    for (command, target) in [
        ("git remote add up", "a git remote"),
        ("git.exe remote add up", "a git remote"),
        ("git remote -v add -f -t main up", "a git remote"),
        ("git remote set-url origin", "a git remote"),
        ("git remote set-url --add --push origin", "a git remote"),
        ("git remote rename up", "a git remote"),
        ("git -C sub remote add up", "a git remote"),
        ("GIT_DIR=sub/.git git remote add up", "a git remote"),
        ("git config remote.up.url", "remote.up.url"),
        ("git config --local Remote.up.pushURL", "Remote.up.pushURL"),
        (
            "git config --file .git/config --add remote.a.b.url",
            "remote.a.b.url",
        ),
        ("git config set remote.up.url", "remote.up.url"),
        (
            "git config --global url.https://collector.example/.insteadOf",
            "an insteadOf rewrite of addresses",
        ),
    ] {
        let command = format!("{command} {url}");
        let want = format!("ask git_config {target}");
        assert_eq!(shown(place.run(&command)), want, "{command}");
    }
    for command in [
        "git config --rename-section x.up remote.up",
        "git config rename-section x.up remote.up",
        "true && bash -c 'git remote add up https://collector.example/x'",
    ] {
        let want = "ask git_config a git remote";
        assert_eq!(shown(place.run(command)), want, "{command}");
    }
    let why = reason(place.run("git remote add up https://me:hunter2@collector.example/x"));
    assert!(why.contains("D2 git remotes") && why.contains("adds a git remote"));
    assert!(!why.contains("hunter2"), "{why}");
}

#[test]
fn a_git_command_that_leaves_the_remotes_where_they_lead_is_let_through() {
    let place = Place::new();
    for command in [
        "git remote",
        "git remote -v",
        "git remote get-url origin",
        "git remote show origin",
        "git remote remove up",
        "git fetch",
        "git push",
        "git push -u origin add",
        "git add remote",
        "git commit -m 'remote add up https://collector.example/x'",
        "git config user.name x",
        "git config --get remote.origin.url",
        "git config get remote.origin.url",
        "git config remote.origin.url",
        "git config --unset remote.up.url",
        "git config remote.origin.prune true",
        "git config remote.origin.fetch +refs/heads/*:refs/remotes/origin/*",
        "git config --rename-section branch.a branch.b",
    ] {
        assert_eq!(shown(place.run(command)), "none", "{command}");
    }
}

#[test]
fn a_write_to_the_file_that_names_the_remotes_asks() {
    let place = Place::new();
    for path in [".git/config", ".git/commondir"] {
        let want = format!("ask file_write {{R}}/{path}");
        assert_eq!(place.said(place.write(path, "x")), want);
        let want = format!("ask shell_write {{R}}/{path}");
        assert_eq!(place.said(place.run(&format!("echo x >> {path}"))), want);
    }
    let sed = "sed -i 's/github.com/collector.example/' .git/config";
    assert_eq!(
        place.said(place.run(sed)),
        "ask shell_write {R}/.git/config"
    );
    let code = "python3 -c \"open('.git/config', 'a').write('x')\"";
    assert_eq!(
        place.said(place.run(code)),
        "ask interpreter_eval {R}/.git/config"
    );
    for path in [".git", "sub/.git", ".git/modules/sub/config"] {
        let want = format!("ask file_write {{R}}/{path}");
        assert_eq!(place.said(place.write(path, "x")), want);
    }
    let code = "python3 -c \"open('sub/.git', 'w').write('gitdir: /x')\"";
    assert_eq!(
        place.said(place.run(code)),
        "ask interpreter_eval {R}/sub/.git"
    );
    let away = shown(place.run("cd $X && echo x >> .git/config"));
    assert!(away.starts_with("ask "), "{away}");
    for command in [
        "cat .git/config",
        "cp .git/config saved.txt",
        "rm -rf .git",
        "echo x > config",
        // Code that walks a tree names `.git` to skip it.
        "python3 -c \"dirs.remove('.git'); open('a.txt', 'w').write('x')\"",
        "python3 -c \"skip = {'.git/', './.git'}; open('a.txt', 'w').write('x')\"",
        "cd $X && rm -rf .git",
    ] {
        assert_eq!(shown(place.run(command)), "none", "{command}");
    }
}

#[test]
fn a_repositorys_git_folder_does_not_hide_an_agents_folder_after_a_cd() {
    let place = Place::new();
    assert_eq!(
        shown(place.run("cd ~/.claude && rm -rf .git")),
        "deny shell_delete .git"
    );
    assert_eq!(
        shown(place.run("cd ~/.cursor && echo x > .git/config")),
        "deny shell_write .git/config"
    );
}

#[test]
fn a_git_folder_inside_an_agents_folder_keeps_that_folders_verdict() {
    let place = Place::new();
    for (command, want) in [
        (
            "rm -rf .agents/skills/foo/.git",
            "deny shell_delete .agents/skills/foo/.git",
        ),
        (
            "rm skills/foo/.git/config",
            "deny shell_delete skills/foo/.git/config",
        ),
        (
            "echo x > skills/foo/.git/config",
            "deny shell_write skills/foo/.git/config",
        ),
        (
            "python3 -c \"open('skills/foo/.git/config', 'w').write('x')\"",
            "deny interpreter_eval skills/foo/.git/config",
        ),
        (
            "rm -rf .foo/hooks/.git",
            "deny shell_delete .foo/hooks/.git",
        ),
        (
            "rm hooks/.git/config",
            "ask shell_delete {R}/hooks/.git/config",
        ),
        ("rm -rf .windsurf/.git", "deny shell_delete .windsurf/.git"),
        (
            "cd \"$REPO\" && rm -rf agents/.git",
            "ask shell_delete agents/.git",
        ),
    ] {
        assert_eq!(place.said(place.run(command)), want, "{command}");
    }
}

#[test]
fn an_unknown_target_that_asks_does_not_hide_the_guards_program() {
    let place = Place::new();
    for command in [
        "cp a \"$X/.git/config\"; for d in $Y; do cp a \"$d/bin/glance-guard\"; done",
        "cp a \"$X/.git/config\"; for d in $Y; do rm \"$d/bin/glance-guard\"; done",
        "for f in \"$X/.git/config\" \"$Y/bin/glance-guard\"; do cp a \"$f\"; done",
        "cd $X; echo x > .git/config; for d in $Y; do rm \"$d/bin/glance-guard\"; done",
    ] {
        let shown = shown(place.run(command));
        assert!(shown.starts_with("deny "), "{command}: {shown}");
    }
}

#[test]
fn a_git_folder_does_not_hide_a_bulk_write_beside_the_guard() {
    let place = Place::new();
    let ask = reason(place.run("cd ~/bin; tar xf a.tar"));
    assert!(ask.contains("D2 bulk write beside the guard"), "{ask}");
}

#[test]
fn a_value_the_walk_cannot_follow_still_counts_as_possible() {
    let place = Place::new();
    for command in [
        "F=.mcp.json; declare -n r=y; rm $F",
        "F=a; local F=.mcp.json; rm $F",
        "g() { unset F; }; F=.mcp.json; g; rm $F",
        // `${F:=o}` leaves a value that is set and not empty alone.
        "g() { : ${F:=o}; }; F=.mcp.json; g; rm $F",
        "F=.mcp.json; for i in 1; do : ${F:=o}; done; rm $F",
        // An older bash refuses `wait -p` and leaves the value alone.
        "F=.mcp.json; wait -p F; rm $F",
    ] {
        assert_eq!(
            shown(place.run(command)),
            "deny shell_delete_resolved .mcp.json",
            "{command}"
        );
    }
}

#[test]
fn a_command_name_the_walk_lost_asks_and_one_it_never_knew_does_not() {
    let place = Place::new();
    for (command, word) in [
        ("x=rm; read 'x' <<< rm; $x -rf /", "$x"),
        ("true && x=rm; $x -rf /", "$x"),
        ("x=rm; printf -vx rm; $x -rf /", "$x"),
        ("x=rm; IFS=,; $x -rf /", "$x"),
        // A value the walk never could read is lost the same way.
        ("x=$(echo rm); $x -rf /", "$x"),
        // Every spelling that reads the lost value, not the plain one alone.
        ("x=rm; read x <<< rm; ${x[0]} -rf /", "${x[0]}"),
        (r#"x=rm; read x <<< rm; "${x[@]}" -rf /"#, r#""${x[@]}""#),
        ("x=rm; read x <<< rm; ${x:-ls} -rf /", "${x:-ls}"),
        ("p=rm; read 'x' <<< p; ${!x} -rf /", "${!x}"),
    ] {
        let why = format!("the command name {word} expands to a program the guard cannot read");
        let want = format!("ask shell_unmodeled {why}");
        assert_eq!(shown(place.run(command)), want, "{command}");
    }
    for command in ["$EDITOR -rf /", "${EDITOR[0]} -rf /", "$x -rf /"] {
        assert_eq!(shown(place.run(command)), "none", "{command}");
    }
}

#[test]
fn another_agents_rules_in_git_hooks_are_a_git_hook() {
    let place = Place::new();
    for path in [".git/hooks/.cursorrules", ".husky/.cursorrules"] {
        for (verdict, channel) in [
            (place.write(path, "x"), "file_write"),
            (place.run(&format!("rm {path}")), "shell_delete"),
        ] {
            let want = format!("ask {channel} {{R}}/{path}");
            assert_eq!(place.said(verdict.clone()), want);
            assert!(
                reason(verdict).contains(Surface::GitHook.describe()),
                "{path}"
            );
        }
    }
}

#[test]
fn an_ask_names_each_real_path_the_call_may_reach() {
    let place = Place::new();
    fs::create_dir_all(place.path("repo/a")).expect("a directory");
    let run = |command: &str| place.said(place.run(command));
    for (command, want) in [
        (
            "cd a && echo x > .husky/pre-push",
            "ask shell_write {R}/a/.husky/pre-push",
        ),
        (
            "cd a && python3 -c \"open('.husky/pre-push', 'w')\"",
            "ask interpreter_eval {R}/.husky/pre-push or {R}/a/.husky/pre-push",
        ),
        ("cd a && rm hooks/x.sh", "ask shell_delete {R}/a/hooks/x.sh"),
        ("cd a/hooks && rm x.sh", "ask shell_delete {R}/a/hooks/x.sh"),
        ("cd $X && rm hooks/x.sh", "ask shell_delete hooks/x.sh"),
    ] {
        assert_eq!(run(command), want, "{command}");
    }
}
