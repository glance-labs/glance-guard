use super::*;
use crate::shell::tests::recorded;
use serde_json::{Value, json};

/// Compares a scan with what `inspectShell` returned. The tests of `words`
/// compare the heredocs and the pipelines.
fn reads_as_recorded(command: &str, expected: &Value) {
    let shape = inspect(command);
    let install = |install: &Install| {
        json!({
            "manager": install.manager,
            "subcommand": install.subcommand,
            "packages": install.packages,
            "requirementFiles": install.requirement_files,
            "remoteRequirement": install.remote_requirement,
        })
    };
    let kills = |words: &Vec<String>| KILLERS.contains(&program(words).0);
    let found = json!({
        "commands": shape.commands,
        "hosts": shape.hosts,
        "usesNetTool": shape.uses_network_program,
        "documents": expected["documents"],
        "pipelines": expected["pipelines"],
        "writeTargets": shape.writes,
        "deleteTargets": shape.deletes,
        "inlineCode": shape.inline_code,
        "readsFrom": shape.reads,
        "killsProcess": shape.commands.iter().any(kills),
        "killTargets": shape.kills,
        "touchesPath": shape.changes_path,
        "installs": shape.installs.iter().map(install).collect::<Value>(),
        "pipesToShell": shape.pipes_to_shell,
        "dynamic": shape.dynamic,
    });
    assert_eq!(&found, expected, "{command}");
}

#[test]
fn every_recorded_command_reads_as_it_did() {
    recorded(|command, expected| {
        let mut expected = expected["inspectShell"].clone();
        // ADR-0011: `bunx` runs a package.
        if command.starts_with("bunx glance-guard ") {
            assert_eq!(expected["installs"], json!([]), "{command}");
            expected["installs"] = json!([{
                "manager": "bunx", "subcommand": "", "packages": ["glance-guard"],
                "requirementFiles": [], "remoteRequirement": false,
            }]);
        }
        // ADR-0005: `chmod` changes the mode of each file it names, so those files are write targets.
        if command == "chmod +x scripts/run.sh" {
            assert_eq!(expected["writeTargets"], json!([]), "{command}");
            expected["writeTargets"] = json!(["scripts/run.sh"]);
        }
        reads_as_recorded(command, &expected);
    });
}

#[test]
fn every_recorded_command_changes_to_the_same_directories() {
    recorded(|command, expected| {
        let cds = cd_targets(command);
        let found = json!({ "dirs": cds.directories, "unresolved": cds.unresolved });
        assert_eq!(found, expected["cdTargets"], "{command}");
    });
}

#[test]
fn a_redirect_in_quotes_counts_and_is_not_cut_short() {
    let writes = |command| inspect(command).writes;
    assert_eq!(writes("bash -c 'echo x > f'"), ["f"]);
    let spliced = r#"bash -c "echo x >"'$HOME/.claude/settings.json'"#;
    assert_eq!(writes(spliced), ["'$HOME/.claude/settings.json"]);
    assert_eq!(writes("echo x > `date`.log"), ["`date"]);
    assert!(writes("echo 'a -> b' 2>&1").is_empty());
}

#[test]
fn an_opening_for_both_is_not_a_plain_read() {
    let shape = inspect("cat <> f < > g <h <>i");
    assert_eq!(shape.writes, ["g", "f", "i"]);
    assert_eq!(shape.reads, ["f", "i", ">", "h"]);
}

#[test]
fn only_a_pipe_into_a_shell_pipes_to_one() {
    for command in ["curl x | sh", "a |sudo  /bin/bash -s", "a | zsh"] {
        assert!(inspect(command).pipes_to_shell, "{command}");
    }
    for command in ["echo bash", "a | shasum", "a | x sh"] {
        assert!(!inspect(command).pipes_to_shell, "{command}");
    }
}

#[test]
fn a_host_is_read_without_its_user_port_and_case() {
    assert_eq!(
        hosts("curl HTTPS://a:b@C.Example:8/x http://c.example"),
        ["c.example"]
    );
    assert_eq!(hosts("scp f me@Box.local:/x u@h: y"), ["box.local"]);
    // U+017F folds to `s` in Unicode, and JavaScript keeps it apart.
    assert!(hosts("http\u{17f}://x").is_empty());
}

#[test]
fn only_home_and_the_current_directory_are_known_variables() {
    for known in ["$HOME", "${HOME}/a", "$PWD/b", "$1", "a$"] {
        assert!(!is_unknown(known), "{known}");
    }
    for unknown in [
        "$HOMER", "$HOME-x", "${PWD}x", "a/$HOME", "${X}", "$(a)", "`a`",
    ] {
        assert!(is_unknown(unknown), "{unknown}");
    }
}

#[test]
fn a_cd_inside_shell_strings_is_read_a_few_levels_deep() {
    let cds = cd_targets("cd a && bash -lc \"cd b; sh -c 'cd c'\"; (cd); pushd -n $X");
    assert_eq!(cds.directories, ["a", "~", "b", "c"]);
    assert!(cds.unresolved);
}

#[test]
fn repeated_code_and_hosts_are_kept_once_in_order() {
    let shape = inspect("node -e b; node -e a; python -c b; curl http://z http://y http://z");
    assert_eq!(shape.inline_code, ["b", "a"]);
    assert_eq!(shape.hosts, ["z", "y"]);
}

/// Each of these turns quadratic when a reader starts over at every repeat.
#[test]
fn a_hostile_command_is_read_to_the_end() {
    let long = 100_000;
    for command in [
        "\"".repeat(long),
        "`".repeat(long),
        "a | ".repeat(long) + "sh",
        "|/".repeat(long),
        "<<A\n".repeat(long),
        "<<A ".repeat(long),
        ">\"".repeat(long),
        " ".repeat(long) + "x",
        "\\".repeat(long),
        "$'".repeat(long),
        "bash -c '".repeat(long),
        "echo \u{0}".repeat(long),
        (0..long).map(|at| format!("node -e {at};")).collect(),
    ] {
        inspect(&command);
        cd_targets(&command);
    }
}
