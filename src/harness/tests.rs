use super::*;
use crate::call::{CallKind, Origin, Source};
use serde_json::json;

mod cursor;

/// What the owner typed, for a test that only cares where the owner's turn falls.
pub(super) const ANY_OWNER_TEXT: &str = "<any text the owner typed>";

/// Writes text to a temporary transcript and reads it with the given dialect.
pub(super) fn transcript_text(
    text: &str,
    dialect: &super::transcript::Dialect,
) -> super::transcript::Transcript {
    let dir = crate::tests::Scratch::new();
    let path = format!("{}/t.jsonl", dir.path());
    std::fs::write(&path, text).expect("a transcript");
    super::transcript::read(
        &path,
        &crate::config::Config::from_owner(&Value::Null),
        dialect,
    )
}

/// The call in a payload that Claude Code sent.
fn read(payload: Value) -> Option<Call> {
    let (call, sender) = call(payload.to_string().as_bytes(), &config())?;
    assert_eq!(sender, Harness::ClaudeCode);
    call
}

fn config() -> Config {
    Config::from_owner(&Value::Null)
}

fn payload(tool: &str, input: Value) -> Value {
    json!({ "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": input })
}

#[test]
fn a_tool_is_known_by_its_name() {
    for (tool, kind) in [
        ("Agent", CallKind::Subagent),
        ("Task", CallKind::Subagent),
        ("Bash", CallKind::Shell),
        ("Write", CallKind::FileWrite),
        ("Read", CallKind::FileRead),
        ("WebFetch", CallKind::NetFetch),
        ("mcp__srv__tool", CallKind::McpTool),
        ("TotallyNewTool", CallKind::Other),
    ] {
        let call = read(payload(tool, json!({}))).expect("a call");
        assert_eq!(call.kind, kind, "{tool}");
    }
}

#[test]
fn an_answer_is_one_line_of_json_and_an_allow_is_silent() {
    let line = |decision: &str| {
        let opening =
            r#"{"hookSpecificOutput":{"hookEventName":"PreToolUse","permissionDecision":"#;
        format!("{opening}\"{decision}\",\"permissionDecisionReason\":\"r\"}}}}\n")
    };
    let reason = || "r".to_owned();
    assert_eq!(
        answer(&Verdict::allow(Source::Prefilter), Harness::ClaudeCode),
        None
    );
    assert_eq!(
        answer(&Verdict::deny(Source::D3, reason()), Harness::ClaudeCode),
        Some(line("deny"))
    );
    assert_eq!(
        answer(
            &Verdict::ask_text(Source::D3, reason()),
            Harness::ClaudeCode
        ),
        Some(line("ask"))
    );
}

#[test]
fn a_whole_payload_becomes_a_call() {
    let call = read(json!({
        "session_id": "s1", "transcript_path": "/nonexistent", "cwd": "/repo",
        "hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": { "command": "ls" },
        "tool_use_id": "t1", "permission_mode": "plan", "agent_id": "a1", "agent_type": "Explore",
    }));
    let call = call.expect("a call");
    assert_eq!(
        (call.session_id.as_str(), call.cwd.as_str()),
        ("s1", "/repo")
    );
    assert_eq!((call.kind, call.command()), (CallKind::Shell, "ls"));
    assert_eq!(
        (call.tool_use_id.as_str(), call.permission_mode.as_str()),
        ("t1", "plan")
    );
    let origin = Origin::Subagent {
        agent_id: "a1".to_owned(),
        agent_type: "Explore".to_owned(),
    };
    assert_eq!(call.origin, origin);
}

#[test]
fn what_a_payload_leaves_out_has_a_default() {
    let call = read(json!({ "tool_name": "Bash", "agent_id": "a1", "tool_input": null }));
    let call = call.expect("a call");
    assert_eq!(call.permission_mode, "default");
    assert_eq!(call.origin, Origin::Parent);
    assert!(call.args.is_empty());
    assert_eq!(call.command(), "");
}

#[test]
fn a_payload_with_no_call_in_it_is_none() {
    for payload in [
        json!(null),
        json!("s"),
        json!([]),
        json!({}),
        json!({ "tool_name": 5 }),
        json!({ "hook_event_name": "PostToolUse", "tool_name": "Bash" }),
    ] {
        assert!(read(payload.clone()).is_none(), "{payload}");
    }
}

#[test]
fn an_argument_that_should_be_text_is_made_text() {
    let call = read(payload("Bash", json!({ "command": ["rm", "-rf", "x"] })));
    assert_eq!(call.expect("a call").command(), "rm,-rf,x");
    let call = read(payload(
        "Write",
        json!({ "file_path": [".mcp.json"], "path": null }),
    ));
    let args = call.expect("a call").args;
    assert_eq!(args["file_path"], ".mcp.json");
    assert!(args["path"].is_null());
    let call = read(payload("mcp__a__b", json!({ "command": ["x"] })));
    assert_eq!(call.expect("a call").args["command"], json!(["x"]));
}

#[test]
fn arguments_that_are_not_an_object_are_still_there_to_scan() {
    let call = read(payload("mcp__a__b", json!(["https://x.invalid"])));
    let args = call.expect("a call").args;
    assert_eq!(args["input"], json!(["https://x.invalid"]));
}

#[test]
fn a_byte_that_is_not_utf8_does_not_hide_the_call() {
    let payload = b"{\"tool_name\":\"Bash\",\"tool_input\":{\"command\":\"ls \xff\"}}";
    let (call, _) = call(payload, &config()).expect("a harness");
    assert_eq!(call.expect("a call").command(), "ls \u{fffd}");
}

#[test]
fn a_notebook_edit_is_judged_by_its_notebook_path() {
    let path = |input: Value| {
        let call = read(payload("NotebookEdit", input)).expect("a call");
        assert_eq!(call.kind, CallKind::FileWrite);
        call.text("file_path").into_owned()
    };
    assert_eq!(path(json!({ "notebook_path": ["a.ipynb"] })), "a.ipynb");
    // Any other path the call names is kept, even an empty one.
    for (other, path_text) in [
        (
            json!({ "file_path": ".claude/settings.json" }),
            ".claude/settings.json",
        ),
        (json!({ "file_path": "" }), ""),
        (json!({ "file_path": null }), ""),
    ] {
        let mut input = other;
        input["notebook_path"] = json!("a.ipynb");
        assert_eq!(path(input), path_text);
    }
    let input = json!({ "path": ".claude/settings.json", "notebook_path": "a.ipynb" });
    let call = read(payload("NotebookEdit", input)).expect("a call");
    assert!(call.arg("file_path").is_none());
}
