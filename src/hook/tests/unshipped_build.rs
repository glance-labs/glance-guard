//! The notice about a build that is unmerged or has uncommitted changes.

use super::super::*;
use crate::build::Build;
use crate::tests::World;
use serde_json::{Value, json};
use std::fs;

const DIRTY: Build = Build {
    commit: "abc",
    problem: "with uncommitted changes",
};

/// The hook's answer to one call in `session`, from `build`.
fn respond_as(world: &World, build: Build, session: &str, tool: &str, input: Value) -> Value {
    let at = world.machine();
    let (home, dir) = (at.home.clone(), at.process_dir.clone());
    let mut machine = Machine::new(home, dir, None, Vec::new(), 7000);
    machine.build = build;
    let payload = json!({
        "hook_event_name": "PreToolUse", "session_id": session, "cwd": world.project(),
        "tool_name": tool, "tool_input": input, "tool_use_id": "t",
    });
    let config = Config::load(&machine);
    let network = Online::new(&machine, &config);
    respond(
        payload.to_string().into_bytes(),
        &machine,
        &config,
        &network,
    )
    .map_or(Value::Null, |line| {
        serde_json::from_str(&line).expect("JSON")
    })
}

fn read(world: &World, build: Build, session: &str) -> Value {
    respond_as(world, build, session, "Read", json!({}))
}

#[test]
fn an_unshipped_build_is_named_once_per_session_without_a_decision() {
    let world = World::new(&[]);
    let notice = json!({ "systemMessage": DIRTY.notice() });
    // Nothing but the message: a decision here would approve or stop the call.
    assert_eq!(read(&world, DIRTY, "one"), notice);
    assert_eq!(read(&world, DIRTY, "one"), Value::Null);
    assert_eq!(read(&world, DIRTY, "two"), notice);
    assert_eq!(read(&world, DIRTY, "one"), Value::Null);
    // A rebuild in the middle of a session changes the rules again.
    let rebuilt = Build {
        commit: "def",
        ..DIRTY
    };
    let renamed = json!({ "systemMessage": rebuilt.notice() });
    assert_eq!(read(&world, rebuilt, "one"), renamed);

    let log = format!("{}/builds.jsonl", world.machine().glance_home);
    let log = fs::read_to_string(log).expect("a log");
    let first = r#"{"ts":7,"session_id":"one","build":"abc, with uncommitted changes"}"#;
    assert_eq!(log.lines().next(), Some(first));
    assert_eq!(log.lines().count(), 3);
}

#[test]
fn a_denial_keeps_its_decision_beside_the_notice() {
    let world = World::new(&[]);
    let write = || json!({ "file_path": ".mcp.json", "content": "{}" });
    let noticed = respond_as(&world, DIRTY, "s", "Write", write());
    let plain = respond_as(&world, DIRTY, "s", "Write", write());
    assert_eq!(noticed["systemMessage"], json!(DIRTY.notice()));
    let decided = &plain["hookSpecificOutput"];
    assert_eq!(decided["permissionDecision"], "deny");
    let reason = decided["permissionDecisionReason"].as_str();
    assert!(reason.is_some_and(|reason| reason.contains("rule: D2")));
    assert_eq!(noticed["hookSpecificOutput"], plain["hookSpecificOutput"]);
}

#[test]
fn a_shipped_or_unknown_build_says_and_logs_nothing() {
    let world = World::new(&[]);
    let shipped = Build {
        commit: "abc",
        problem: "",
    };
    for build in [shipped, Build::default()] {
        assert_eq!(read(&world, build, "s"), Value::Null);
    }
    assert!(!fs::exists(format!("{}/builds.jsonl", world.machine().glance_home)).expect("read"));
}

/// Otherwise every call of the session would show it.
#[test]
fn a_notice_that_cannot_be_recorded_is_not_shown() {
    let world = World::new(&[]);
    let log = format!("{}/builds.jsonl", world.machine().glance_home);
    fs::create_dir_all(log).expect("a directory in the log's place");
    assert_eq!(read(&world, DIRTY, "s"), Value::Null);
}
