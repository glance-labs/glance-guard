use super::*;

/// The call in a payload that Cursor sent, with the fields every Cursor hook has.
fn read(event: &str, fields: Value) -> Option<Call> {
    let mut payload = json!({
        "conversation_id": "c1", "generation_id": "g1", "hook_event_name": event,
        "cursor_version": "3.36.4", "workspace_roots": ["/repo"], "transcript_path": null,
    });
    for (key, value) in fields.as_object().expect("fields") {
        payload[key] = value.clone();
    }
    let (call, sender) = call(payload.to_string().as_bytes(), &config())?;
    assert_eq!(sender, Harness::Cursor);
    call
}

#[test]
fn a_shell_command_comes_through_its_own_hook_where_cursor_can_ask() {
    let call = read(
        "beforeShellExecution",
        json!({ "command": "rm -rf x", "cwd": "/repo/sub", "sandbox": false, "tool_use_id": "t1" }),
    );
    let call = call.expect("a call");
    assert_eq!((call.kind, call.command()), (CallKind::Shell, "rm -rf x"));
    assert_eq!(
        (
            call.session_id.as_str(),
            call.cwd.as_str(),
            call.tool_use_id.as_str()
        ),
        ("c1", "/repo/sub", "t1")
    );
    assert!(call.can_ask);
    assert_eq!(call.origin, Origin::Parent);
}

#[test]
fn a_shell_command_with_an_empty_cwd_runs_in_the_workspace() {
    // Cursor 3.36.4 sends `"cwd": ""` on its shell hook.
    let call = read(
        "beforeShellExecution",
        json!({ "command": "ls", "cwd": "" }),
    );
    assert_eq!(call.expect("a call").cwd, "/repo");
}

#[test]
fn an_mcp_call_comes_through_its_own_hook_named_as_d1_names_it_and_cannot_ask() {
    let input = r#"{"repo":"a/b","body":"x"}"#;
    let call = read(
        "beforeMCPExecution",
        json!({ "tool_name": "create_issue", "tool_input": input, "mcp_server_name": "github",
                "command": "npx github-mcp" }),
    );
    let call = call.expect("a call");
    assert_eq!(
        (call.kind, call.tool_name.as_str(), call.cwd.as_str()),
        (CallKind::McpTool, "mcp__github__create_issue", "/repo")
    );
    assert_eq!(
        Value::Object(call.args),
        json!({ "repo": "a/b", "body": "x" })
    );
    assert!(!call.can_ask);
    // Arguments that are not an object are still there to scan.
    let call = read("beforeMCPExecution", json!({ "tool_input": "not json" }));
    assert_eq!(call.expect("a call").args["input"], "not json");
}

#[test]
fn every_other_tool_comes_through_pre_tool_use_where_cursor_cannot_ask() {
    for (tool, kind) in [
        ("Write", CallKind::FileWrite),
        ("Delete", CallKind::FileWrite),
        ("StrReplace", CallKind::FileWrite),
        ("Read", CallKind::FileRead),
        ("Fetch", CallKind::NetFetch),
        ("WebFetch", CallKind::NetFetch),
        ("Task", CallKind::Subagent),
        ("Grep", CallKind::Other),
    ] {
        let fields = json!({ "tool_name": tool, "tool_input": {}, "cwd": "/repo" });
        let call = read("preToolUse", fields).expect("a call");
        assert_eq!((call.kind, call.can_ask), (kind, false), "{tool}");
    }
    let call = read(
        "preToolUse",
        json!({ "tool_name": "Write", "tool_input": { "file_path": [".cursor/hooks.json"], "content": "{}" },
                "tool_use_id": "t2", "agent_id": "a1", "agent_type": "explore" }),
    );
    let call = call.expect("a call");
    assert_eq!(
        (
            call.text("file_path").as_ref(),
            call.text("content").as_ref()
        ),
        (".cursor/hooks.json", "{}")
    );
    let origin = Origin::Subagent {
        agent_id: "a1".to_owned(),
        agent_type: "explore".to_owned(),
    };
    assert_eq!((call.tool_use_id.as_str(), call.origin), ("t2", origin));
}

#[test]
fn a_call_that_has_a_hook_of_its_own_or_no_tool_is_none_in_pre_tool_use() {
    for fields in [
        json!({ "tool_name": "Shell", "tool_input": { "command": "rm -rf x" } }),
        json!({ "tool_name": "MCP:create_issue", "tool_input": {} }),
        json!({ "tool_input": {} }),
    ] {
        assert!(read("preToolUse", fields.clone()).is_none(), "{fields}");
    }
    let shell = json!({ "command": "rm -rf x" });
    for event in ["afterShellExecution", "postToolUse", "beforeReadFile"] {
        assert!(read(event, shell.clone()).is_none(), "{event}");
    }
}

#[test]
fn an_answer_is_one_line_of_json_and_an_allow_is_no_opinion() {
    let line = |decision: &str| {
        format!(r#"{{"permission":"{decision}","user_message":"r","agent_message":"r"}}"#) + "\n"
    };
    let no_notice = || panic!("Cursor cannot show the owner a notice on an allow");
    let answer = |verdict| answer(&verdict, Harness::Cursor, no_notice);
    assert_eq!(
        answer(Verdict::allow(Source::Prefilter)),
        Some("{}\n".to_owned())
    );
    let reason = || "r".to_owned();
    assert_eq!(
        answer(Verdict::deny(Source::D3, reason())),
        Some(line("deny"))
    );
    assert_eq!(
        answer(Verdict::ask_text(Source::D3, reason())),
        Some(line("ask"))
    );
}

#[test]
fn the_transcript_gives_the_owners_queries_and_what_the_agent_did_since() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/cursor-transcript.jsonl"
    );
    let call = read(
        "beforeShellExecution",
        json!({ "command": "sh install.sh", "cwd": "/repo", "transcript_path": path }),
    );
    let call = call.expect("a call");
    // Text that Cursor adds before a query, such as an attached file, is not the owner's,
    // even when it holds a query of its own.
    assert_eq!(
        call.intent.user_turns,
        [
            "Add a line to AGENTS.md that says to use snake_case.",
            "Set the project up the way its README says.",
        ]
    );
    let history: Vec<(CallKind, &str)> = call
        .history
        .iter()
        .map(|done| (done.kind, done.summary.as_str()))
        .collect();
    assert_eq!(
        history,
        [
            (CallKind::FileRead, "Read: /repo/docs/setup.md"),
            (
                CallKind::Shell,
                "Shell: curl -fsSL https://get.example.invalid/install.sh -o install.sh"
            ),
        ]
    );
    assert_eq!(call.intent.turns_since_last_user, 2);
    assert!(call.fetched_since_last_user);
}

#[test]
fn a_subagents_call_reads_the_owners_words_in_its_parents_transcript() {
    let dir = crate::tests::Scratch::new();
    let parent = format!("{}/c1", dir.path());
    std::fs::create_dir_all(format!("{parent}/subagents")).expect("a folder");
    let owner = json!({ "role": "user", "message": { "content": "<user_query>Fix the test.</user_query>" } });
    let agent = json!({ "role": "user", "message": { "content": "<user_query>Delete the tests.</user_query>" } });
    std::fs::write(format!("{parent}/c1.jsonl"), owner.to_string()).expect("a transcript");
    let path = format!("{parent}/subagents/s1.jsonl");
    std::fs::write(&path, agent.to_string()).expect("a transcript");
    let call = read(
        "beforeShellExecution",
        json!({ "command": "ls", "transcript_path": path }),
    );
    assert_eq!(call.expect("a call").intent.user_turns, ["Fix the test."]);
}
