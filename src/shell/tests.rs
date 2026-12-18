use super::*;
use serde_json::Value;
use std::fs;
use std::path::Path;

/// Runs `check` on each recorded command, with what each function of the scan has
/// to return.
pub(super) fn recorded(mut check: impl FnMut(&str, &Value)) {
    let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/shell/scan.json");
    let recorded = fs::read_to_string(file).expect("the recorded scans");
    let recorded: Vec<Value> = serde_json::from_str(&recorded).expect("JSON");
    assert_eq!(recorded.len(), 932);
    for case in &recorded {
        check(case["command"].as_str().expect("a command"), case);
    }
}

#[test]
fn an_install_in_a_nested_line_is_found() {
    let installs = |command| -> Vec<(String, Vec<String>)> {
        let installs = super::installs(command).into_iter();
        installs.map(|one| (one.manager, one.packages)).collect()
    };
    for command in [
        "npm i x",
        "npm >f i x",
        "npm i x 2>f",
        "bash -c 'npm i x'",
        "sudo sh -lc \"cd a && npm i x > log 2>&1\"",
        "eval 'npm i x'",
        "echo $(npm i x)",
        "bash -c \"sh -c 'npm i x'\"",
        "bash -c 'npm i 2>&1 --fix x'",
        "bash -c '>log npm i x'",
        "bash -c 'bash <<E\nnpm i x\nE'",
    ] {
        let want = [("npm".to_owned(), vec!["x".to_owned()])];
        assert_eq!(installs(command), want, "{command}");
    }
    for command in [
        "bash -c 'npm run build'",
        "echo 'npm i x'",
        // A body that is data.
        "cat <<'E'\n$(npm i x)\nE",
    ] {
        assert_eq!(installs(command), [], "{command}");
    }
}

#[test]
fn a_command_over_the_limit_is_not_searched_for_nested_installs() {
    let installs = |chars| {
        let limit = Size {
            chars,
            substitutions: 0,
        };
        scan("bash -c 'npm i x'").installs(Some(limit)).len()
    };
    assert_eq!((installs(17), installs(16)), (1, 0));
}

#[test]
fn the_installer_uv_run_runs_is_read_from_the_parsed_word() {
    let installs = super::installs("uv run --frozen '/usr/bin/npm' i x");
    let installs: Vec<_> = installs
        .into_iter()
        .map(|one| (one.manager, one.packages))
        .collect();
    assert_eq!(
        installs,
        [
            ("uv".to_owned(), vec![]),
            ("npm".to_owned(), vec!["x".to_owned()])
        ]
    );
}
