//! Checks on the source and the package rather than on a verdict.

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .expect("a readable directory")
        .map(|entry| entry.expect("a readable entry").path())
        .filter(|path| !path.ends_with(".DS_Store"))
        .flat_map(|path| match path.is_dir() {
            true => files_under(&path),
            false => vec![path],
        })
        .collect()
}

/// Every line of the source, with its file's path from `src/`.
fn source_lines() -> Vec<(String, String)> {
    let src = root().join("src");
    let files = files_under(&src);
    assert!(!files.is_empty(), "no source file was scanned");
    files
        .iter()
        .flat_map(|file| {
            let name = file.strip_prefix(&src).expect("a file under src");
            let name = name.to_string_lossy().replace('\\', "/");
            let text = fs::read_to_string(file).expect("a readable source file");
            text.lines()
                .map(|line| (name.clone(), line.to_owned()))
                .collect::<Vec<_>>()
        })
        .collect()
}

fn cargo(args: &[&str]) -> String {
    let out = Command::new(env!("CARGO"))
        .args(args)
        .current_dir(root())
        .output()
        .expect("cargo runs");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("UTF-8 from cargo")
}

/// A raw NUL makes `grep` and `git diff` treat the file as binary and skip it.
#[test]
fn no_source_file_holds_a_raw_nul() {
    let mut scanned = 0;
    for dir in ["src", "tests", "docs", "scripts", ".github"] {
        for file in files_under(&root().join(dir)) {
            let bytes = fs::read(&file).expect("a readable file");
            assert!(!bytes.contains(&0), "{} holds a raw NUL", file.display());
            scanned += 1;
        }
    }
    assert!(scanned > 0);
}

#[test]
fn the_package_ships_one_binary_named_glance_guard() {
    let metadata = cargo(&["metadata", "--no-deps", "--format-version=1", "--locked"]);
    let metadata: Value = serde_json::from_str(&metadata).expect("JSON from cargo");
    let targets = metadata["packages"][0]["targets"]
        .as_array()
        .expect("targets");
    let binaries: Vec<&Value> = targets
        .iter()
        .filter(|target| target["kind"][0] == "bin")
        .map(|target| &target["name"])
        .collect();
    assert_eq!(binaries, ["glance-guard"]);
}

#[test]
fn the_help_names_the_shipped_binary() {
    let out = Command::new(env!("CARGO_BIN_EXE_glance-guard"))
        .arg("--help")
        .output()
        .expect("the binary runs");
    assert!(out.stdout.starts_with(b"Usage: glance-guard "));
}

#[test]
fn the_package_holds_the_source_and_no_contributor_docs() {
    let listed = cargo(&["package", "--list", "--allow-dirty", "--locked"]);
    let files: Vec<&str> = listed.lines().collect();
    assert!(files.contains(&"README.md"));
    assert!(
        files
            .iter()
            .any(|file| file.replace('\\', "/") == "src/main.rs")
    );
    for file in files {
        let name = file.to_lowercase();
        assert!(!name.ends_with("contributing.md") && !name.ends_with("developing.md"));
    }
}

/// The remedy a block prints has to run, so it names the binary that ships.
#[test]
fn no_source_names_a_grant_command_on_another_binary() {
    const GRANTS: [&str; 4] = ["allow-write", "allow-host", "approve-tool", "allow-package"];
    let names_a_remedy = |(_, line): &(String, String)| line.contains("glance-guard allow-write");
    assert!(source_lines().iter().any(names_a_remedy));
    for (file, line) in source_lines() {
        let words: Vec<&str> = line
            .split(|c: char| !(c.is_alphanumeric() || c == '-' || c == '_'))
            .filter(|word| !word.is_empty())
            .collect();
        for pair in words.windows(2) {
            assert!(
                !(pair[0] == "glance" && GRANTS.contains(&pair[1])),
                "{file}: {line}"
            );
        }
    }
}

/// FR-18. A process opens its own sockets, so starting one counts as reaching the network.
#[test]
fn only_the_named_modules_reach_the_network_or_start_a_process() {
    const ALLOWED: [&str; 2] = [
        // The judge's request and D5's registry lookup both go out through it.
        "network/http.rs",
        // Local git reads only, no network.
        "project/git.rs",
    ];
    // `ureq` is the HTTPS crate, which opens its sockets out of this test's sight.
    const APIS: [&str; 6] = [
        "std::net",
        "TcpStream",
        "UdpSocket",
        "process::Command",
        "Command::new",
        "ureq",
    ];
    for (file, line) in source_lines() {
        if is_test_code(&file) {
            continue;
        }
        let reaches = APIS.iter().any(|api| line.contains(api));
        assert!(
            !reaches || ALLOWED.contains(&file.as_str()),
            "{file}: {line}"
        );
    }
}

/// Test code is in `tests.rs` or under `tests/`, and no release contains it.
fn is_test_code(file: &str) -> bool {
    file.split('/')
        .any(|part| part == "tests" || part == "tests.rs")
}

/// Without this, code that ships could hide from the scan above in a `tests.rs`.
#[test]
fn no_release_contains_test_code() {
    let mut before = String::new();
    let mut found = 0;
    for (file, line) in source_lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        if words.ends_with(&["mod", "tests;"]) && !is_test_code(&file) {
            assert_eq!(before.trim(), "#[cfg(test)]", "{file}: {line}");
            found += 1;
        }
        assert!(!line.contains("tests.rs\""), "{file} includes a test file");
        before = line;
    }
    assert!(found > 0);
}
