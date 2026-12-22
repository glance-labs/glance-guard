//! The notice about a guard whose own program changed while a session ran.

use super::super::*;
use crate::tests::World;
use serde_json::{Value, json};
use std::fs;

struct Guard {
    world: World,
    program: String,
}

impl Guard {
    fn new() -> Self {
        let world = World::new(&[]);
        let program = format!("{}/guard.exe", world.project());
        let guard = Self { world, program };
        guard.build("one");
        guard
    }

    /// Puts another program in the place of the one that runs.
    fn build(&self, contents: &str) {
        fs::write(&self.program, contents).expect("a program");
    }

    fn machine(&self) -> Machine {
        let at = self.world.machine();
        let (home, dir) = (at.home.clone(), at.process_dir.clone());
        Machine::new(home, dir, Some(self.program.clone()), Vec::new(), 7000)
    }

    fn install(&self) {
        Project::new(&self.machine(), "").record_install();
    }

    /// The hook's answer to one call in `session`.
    fn call(&self, session: &str, tool: &str, input: Value) -> Value {
        let machine = self.machine();
        let payload = json!({
            "hook_event_name": "PreToolUse", "session_id": session, "cwd": self.world.project(),
            "tool_name": tool, "tool_input": input, "tool_use_id": "t",
        });
        let config = Config::load(&machine);
        let network = Online::new(&machine, &config);
        let payload = payload.to_string().into_bytes();
        let line = respond(payload, &machine, &config, &network);
        line.map_or(Value::Null, |line| {
            serde_json::from_str(&line).expect("JSON")
        })
    }

    fn read(&self, session: &str) -> Value {
        self.call(session, "Read", json!({}))
    }

    fn log(&self) -> String {
        format!("{}/binaries.jsonl", self.machine().glance_home)
    }
}

#[test]
fn a_change_during_a_session_is_told_once_without_a_decision() {
    let guard = Guard::new();
    assert_eq!(guard.read("a"), Value::Null);
    assert_eq!(guard.read("b"), Value::Null);
    guard.build("another");

    let told = guard.read("a");
    // Nothing but the message: a decision here would approve or stop the call.
    assert_eq!(told.as_object().map(|answer| answer.len()), Some(1));
    let message = told["systemMessage"].as_str().expect("a message");
    // The hashes of "one" and "another".
    for part in ["7692c3ad", "ae448ac8", &guard.program] {
        assert!(message.contains(part), "{message}");
    }
    assert_eq!(guard.read("a"), Value::Null);
    // Each session that ran the old one is told, and one that never did is not.
    assert_ne!(guard.read("b"), Value::Null);
    assert_eq!(guard.read("new"), Value::Null);
}

#[test]
fn a_change_that_guard_install_registered_is_not_told() {
    let guard = Guard::new();
    guard.install();
    guard.read("s");
    guard.build("another");
    guard.install();
    assert_eq!(guard.read("s"), Value::Null);
    guard.build("a third one");
    assert_ne!(guard.read("s"), Value::Null);
}

#[test]
fn the_same_program_written_again_is_not_told() {
    let guard = Guard::new();
    guard.read("s");
    let file = fs::File::options().write(true).open(&guard.program);
    let later = std::time::UNIX_EPOCH + Duration::from_secs(5);
    file.and_then(|file| file.set_modified(later))
        .expect("a time");
    assert_eq!(guard.read("s"), Value::Null);
    let log = fs::read_to_string(guard.log()).expect("a log");
    assert_eq!(log.lines().count(), 2);
}

#[test]
fn a_denial_keeps_its_decision_beside_the_notice() {
    let guard = Guard::new();
    let write = || json!({ "file_path": ".mcp.json", "content": "{}" });
    let plain = guard.call("s", "Write", write());
    guard.build("another");
    let told = guard.call("s", "Write", write());
    assert!(told["systemMessage"].is_string());
    assert_eq!(plain["hookSpecificOutput"]["permissionDecision"], "deny");
    assert_eq!(told["hookSpecificOutput"], plain["hookSpecificOutput"]);
}

/// Otherwise every call of the session would show it.
#[test]
fn a_change_that_cannot_be_recorded_is_not_told() {
    let guard = Guard::new();
    guard.read("s");
    let log = fs::read(guard.log()).expect("a log");
    fs::remove_file(guard.log()).expect("removed");
    fs::create_dir(guard.log()).expect("a directory in the log's place");
    guard.build("another");
    assert_eq!(guard.read("s"), Value::Null);
    fs::remove_dir(guard.log()).expect("removed");
    fs::write(guard.log(), log).expect("the log again");
    assert_ne!(guard.read("s"), Value::Null);
}
