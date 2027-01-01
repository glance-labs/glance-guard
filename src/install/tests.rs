use super::*;
use crate::machine::StateDirFrom;
use crate::tests::Scratch;
use serde_json::json;

/// A machine whose home, settings and binary are in `scratch`.
fn machine(scratch: &Scratch) -> Machine {
    let path = |name: &str| machine::resolve(scratch.path(), name);
    let binary = path("bin/glance-guard");
    fs::create_dir_all(path("bin")).expect("a directory");
    fs::write(&binary, "").expect("a file");
    let env = vec![("CLAUDE_CONFIG_DIR".to_owned(), path("claude"))];
    Machine::new(path("home"), path(""), Some(binary), env, 1_700_000_123_456)
}

#[test]
fn only_a_copy_in_the_temporary_directory_is_short_lived_by_its_path() {
    let place = |dir| short_lived_place(dir, Path::new("/tmp/w"));
    assert_eq!(
        place("/tmp/w/pkg/dist/guard"),
        Some("a temporary directory")
    );
    for dir in [
        // In a cache folder of npm, which no binary of the guard runs from.
        "/Users/x/.npm/_npx/9a1/node_modules/glance-guard/dist/guard",
        "/usr/local/lib/node_modules/glance-guard/dist/guard",
        "/opt/homebrew/lib/node_modules/glance-guard/dist/guard",
        "/Users/x/dev/glance-guard/dist/guard",
    ] {
        assert_eq!(place(dir), None, "{dir}");
    }
}

#[test]
fn a_build_folder_is_known_by_the_mark_cargo_leaves_in_it() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    fs::create_dir_all(path("out/release")).expect("a directory");
    let program = path("out/release/glance-guard");
    let elsewhere = path("tmp");
    let place = || short_lived_place(&program, Path::new(&elsewhere));
    assert_eq!(place(), None);
    fs::write(path("out/CACHEDIR.TAG"), "").expect("a file");
    assert_eq!(place(), Some("a build or cache folder"));
}

/// The command to run once the binary is somewhere durable is the one the owner typed.
#[test]
fn a_refusal_gives_back_the_owners_state_dir() {
    let scratch = Scratch::new();
    let machine = machine(&scratch).with_state_dir("my state", StateDirFrom::Flag);
    let refused = durable_program(&machine).expect_err("refused");
    let dir = quote(&machine::resolve(scratch.path(), "my state"));
    let again = format!("\n  glance-guard guard install --state-dir {dir}\n");
    assert!(refused.contains(&again), "{refused}");
}

#[cfg(unix)]
#[test]
fn a_temporary_directory_is_known_by_either_spelling() {
    let scratch = Scratch::new();
    let path = |name: &str| machine::resolve(scratch.path(), name);
    fs::create_dir_all(path("real")).expect("a directory");
    std::os::unix::fs::symlink(path("real"), path("temp")).expect("a link");
    fs::write(path("real/glance-guard"), "").expect("a file");
    for program in [path("real/glance-guard"), path("temp/glance-guard")] {
        for temp in [path("real"), path("temp")] {
            let place = short_lived_place(&program, Path::new(&temp));
            assert_eq!(place, Some("a temporary directory"), "{program} {temp}");
        }
    }
    assert_eq!(
        short_lived_place(&path("realm/x"), Path::new(&path("real"))),
        None
    );
}

#[test]
fn a_binary_that_cannot_be_found_is_not_registered() {
    let scratch = Scratch::new();
    let mut machine = machine(&scratch);
    for executable in [None, Some(machine::resolve(scratch.path(), "gone"))] {
        machine.executable = executable;
        let refused = durable_program(&machine);
        assert!(refused.is_err_and(|why| why.starts_with("Refusing to install: cannot tell")));
    }
}

#[test]
fn only_the_guards_own_hook_is_taken_for_it() {
    for (command, ours) in [
        ("/x/glance-guard hook", true),
        ("glance-guard hook", true),
        (
            "GLANCE_TRACE=1 '/my apps/glance-guard' hook 2>/dev/null",
            true,
        ),
        ("/my\\ apps/glance-guard hook", true),
        ("\"C:/Program Files/glance-guard.exe\" hook", true),
        ("C:\\tools\\Glance-Guard.exe hook", true),
        ("/x/glance-guard --state-dir /s hook", true),
        ("/x/glance-guard --state-dir=/s hook", true),
        // The hook runs it and refuses the missing path, so it is the guard's.
        ("/x/glance-guard --state-dir hook", true),
        ("/x/glance-guard --state-dir hook --wat", false),
        ("/x/glance-guard --wat hook", false),
        ("/x/glance-guard status", false),
        ("/x/glance-guard", false),
        ("/x/my-glance-guard hook", false),
        ("/x/glance-guard-wrapper hook", false),
        ("/x/glance-guard/other hook", false),
        ("echo 'glance-guard hook'", false),
        ("", false),
    ] {
        let found = registered_program(&json!({ "command": command }), "/y/z");
        assert_eq!(found.is_some(), ours, "{command}");
    }
    for hook in [
        json!(null),
        json!([]),
        json!({ "command": 1 }),
        json!({ "type": "prompt" }),
    ] {
        assert_eq!(registered_program(&hook, ""), None, "{hook}");
    }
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
