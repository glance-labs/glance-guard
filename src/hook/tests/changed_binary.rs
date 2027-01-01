//! The notice about a guard whose own program changed while a session ran.

use super::super::*;
use crate::project::INSTALL;
use crate::tests::World;
use serde_json::{Value, json};
use std::fs;

/// A machine whose guard is the file `guard.exe` in the project.
fn guard(world: &World) -> Machine {
    let at = world.machine();
    let program = format!("{}/guard.exe", world.project());
    fs::write(&program, "one").expect("a program");
    let (home, dir) = (at.home.clone(), at.process_dir.clone());
    Machine::new(home, dir, Some(program), Vec::new(), 7000)
}

fn replace(machine: &Machine, contents: &str) {
    let program = machine.executable.as_deref().expect("a program");
    fs::write(program, contents).expect("a program");
}

/// The hook's answer to a write that D2 denies, or to a read that is allowed.
fn call(machine: &Machine, session: &str, tool: &str) -> Value {
    let payload = json!({
        "hook_event_name": "PreToolUse", "session_id": session, "cwd": machine.process_dir,
        "tool_name": tool, "tool_input": { "file_path": ".mcp.json", "content": "{}" },
    });
    let config = Config::load(machine);
    let network = Online::new(machine, &config);
    let answer = respond(payload.to_string().into_bytes(), machine, &config, &network);
    answer.map_or(Value::Null, |line| {
        serde_json::from_str(&line).expect("JSON")
    })
}

#[test]
fn a_changed_program_is_told_once_in_each_open_session() {
    let world = World::new(&[]);
    let machine = guard(&world);
    assert_eq!(call(&machine, "a", "Read"), Value::Null);
    let denied = call(&machine, "b", "Write");
    assert_eq!(denied["hookSpecificOutput"]["permissionDecision"], "deny");
    replace(&machine, "another");

    let mut told = call(&machine, "a", "Read");
    assert!(told["systemMessage"].is_string());
    // Any decision here would approve or stop the call.
    told.as_object_mut()
        .expect("an answer")
        .remove("systemMessage");
    assert_eq!(told, json!({}));
    assert_eq!(call(&machine, "a", "Read"), Value::Null);
    assert_eq!(call(&machine, "new", "Read"), Value::Null);

    let told = call(&machine, "b", "Write");
    assert!(told["systemMessage"].is_string());
    assert_eq!(told["hookSpecificOutput"], denied["hookSpecificOutput"]);
}

#[test]
fn a_program_that_guard_install_registered_is_not_told() {
    let world = World::new(&[]);
    let machine = guard(&world);
    call(&machine, "s", "Read");
    replace(&machine, "another");
    Project::new(&machine, "").binary_change(INSTALL);
    assert_eq!(call(&machine, "s", "Read"), Value::Null);
}
