use super::*;
use crate::call::CallKind;
use crate::tests::Scratch;
use serde_json::json;

fn scan(lines: &[Value]) -> Transcript {
    let lines: Vec<String> = lines.iter().map(Value::to_string).collect();
    scan_text(&lines.join("\n"))
}

fn scan_text(text: &str) -> Transcript {
    let dir = Scratch::new();
    let path = format!("{}/t.jsonl", dir.path());
    std::fs::write(&path, text).expect("a transcript");
    read(&path, &Config::from_owner(&Value::Null))
}

fn owner(text: &str) -> Value {
    json!({ "message": { "role": "user", "content": text } })
}

fn agent(tools: &[(&str, Value)]) -> Value {
    let block =
        |(name, input): &(&str, Value)| json!({ "type": "tool_use", "name": name, "input": input });
    let blocks: Vec<Value> = tools.iter().map(block).collect();
    json!({ "message": { "role": "assistant", "content": blocks } })
}

fn summaries(found: &Transcript) -> Vec<&str> {
    let history = found.history.iter();
    history.map(|record| record.summary.as_str()).collect()
}

#[test]
fn a_transcript_of_43_mb_is_read_from_its_end() {
    let line =
        json!({ "message": { "role": "user", "content": [{ "type": "text", "text": "hello" }] } });
    let found = scan_text(&format!("{line}\n").repeat(600_000));
    assert_eq!(found.intent.user_turns, ["hello"; 5]);
    assert_eq!(found.intent.turns_since_last_user, 0);
    assert!(!found.fetched && found.history.is_empty());
}

#[test]
fn the_intent_window_holds_the_owners_last_messages_and_not_tool_results() {
    let mut lines: Vec<Value> = (1..=6).map(|n| owner(&format!("turn {n}"))).collect();
    lines.push(json!({ "role": "user", "content": [{ "type": "text", "text": " in blocks " }, { "type": "image" }] }));
    lines.push(agent(&[]));
    lines.push(json!({ "message": { "role": "user", "content": [{ "type": "tool_result" }] } }));
    let found = scan(&lines);
    let want = ["turn 3", "turn 4", "turn 5", "turn 6", "in blocks"];
    assert_eq!(found.intent.user_turns, want);
    assert_eq!(found.intent.turns_since_last_user, 1);
}

#[test]
fn text_that_the_host_wrote_is_not_the_owners() {
    let said = |text: &str, marks: Value| {
        let mut line = owner(text);
        let marks = marks.as_object().expect("an object").clone();
        line.as_object_mut().expect("an object").extend(marks);
        line
    };
    for line in [
        said("a skill's instructions", json!({ "isMeta": true })),
        said(
            "a summary of the session",
            json!({ "isCompactSummary": true }),
        ),
        said(
            "a task ended",
            json!({ "origin": { "kind": "task-notification" } }),
        ),
        said(
            "another agent's message",
            json!({ "isMeta": true, "origin": { "kind": "peer" } }),
        ),
        owner("\n<local-command-stdout>out</local-command-stdout>"),
        owner("<bash-stderr>out</bash-stderr>"),
        owner("<bash-input>cat a</bash-input><bash-stdout>out</bash-stdout>"),
    ] {
        let fetch = agent(&[("WebFetch", json!({ "url": "https://x.invalid" }))]);
        let found = scan(&[owner("go"), fetch, line.clone()]);
        assert_eq!(found.intent.user_turns, ["go"], "{line}");
        assert_eq!(found.intent.turns_since_last_user, 1, "{line}");
        assert!(found.fetched, "{line}");
    }
    let typed = said(
        "typed",
        json!({ "origin": { "kind": "human" }, "isMeta": false }),
    );
    let pasted = said(
        "<bash-stdout>out</bash-stdout> is wrong",
        json!({ "origin": { "kind": "human" } }),
    );
    let found = scan(&[owner("go"), typed, pasted]);
    let want = ["go", "typed", "<bash-stdout>out</bash-stdout> is wrong"];
    assert_eq!(found.intent.user_turns, want);
}

#[test]
fn a_message_sent_while_the_agent_works_is_the_owners() {
    let queued = |mode: &str, origin: &str, prompt: Value| {
        json!({ "type": "attachment", "attachment": {
            "type": "queued_command", "commandMode": mode, "origin": { "kind": origin }, "prompt": prompt,
        } })
    };
    let blocks = json!([{ "type": "text", "text": "in blocks" }, { "type": "image" }]);
    let found = scan(&[
        owner("go"),
        agent(&[("WebFetch", json!({ "url": "https://x.invalid" }))]),
        queued("prompt", "human", json!("use left-pad")),
        queued("prompt", "human", blocks),
        agent(&[]),
        queued("prompt", "peer", json!("another agent's message")),
        queued("bash", "human", json!("ls")),
        queued(
            "task-notification",
            "task-notification",
            json!("a task ended"),
        ),
    ]);
    assert_eq!(found.intent.user_turns, ["go", "use left-pad", "in blocks"]);
    assert_eq!(found.intent.turns_since_last_user, 1);
    assert!(!found.fetched);
}

#[test]
fn a_message_is_cut_to_the_configured_length() {
    let found = scan(&[owner(&"é".repeat(3000))]);
    assert_eq!(found.intent.user_turns, ["é".repeat(2000)]);
}

#[test]
fn history_is_what_the_agent_did_since_the_owner_spoke() {
    let found = scan(&[
        agent(&[("Bash", json!({ "command": "before" }))]),
        owner("go"),
        agent(&[("Bash", json!({ "command": " ls\n\t-la " }))]),
        agent(&[("WebSearch", json!({ "query": "rust" }))]),
        agent(&[("Edit", json!({ "file_path": "a.txt", "new_string": "x" }))]),
        agent(&[("mcp__a__b", json!({ "k": ["v", 1] })), ("", json!({}))]),
        agent(&[("Glob", Value::Null)]),
        agent(&[("Bash", json!({ "command": "x".repeat(400) }))]),
    ]);
    let long = format!("Bash: {}", "x".repeat(294));
    assert_eq!(
        summaries(&found),
        [
            "Bash: ls -la",
            "WebSearch: rust",
            "Edit: a.txt",
            r#"mcp__a__b: {"k":["v",1]}"#,
            "Glob: {}",
            &long,
        ]
    );
    assert_eq!(found.history[3].kind, CallKind::McpTool);
    assert_eq!(found.history[3].tool_name, "mcp__a__b");
}

#[test]
fn a_long_session_keeps_only_the_last_calls() {
    let mut lines = vec![owner("go")];
    let call = |n: usize| agent(&[("Bash", json!({ "command": n.to_string() }))]);
    lines.extend((0..100).map(call));
    let found = scan(&lines);
    assert_eq!(found.history.len(), HISTORY_MAX);
    assert_eq!(found.history[0].summary, "Bash: 60");
    assert_eq!(found.intent.turns_since_last_user, 100);
}

#[test]
fn a_turn_is_one_reply_however_many_lines_it_takes() {
    let part = |id: &str| json!({ "message": { "role": "assistant", "id": id, "content": [] } });
    let result = json!({ "message": { "role": "user", "content": [{ "type": "tool_result" }] } });
    let found = scan(&[
        owner("go"),
        part("msg_1"),
        json!({ "type": "ai-title" }),
        part("msg_1"),
        result.clone(),
        part("msg_1"),
        result,
        json!({ "type": "attachment", "attachment": { "type": "date" } }),
        part("msg_2"),
        part("msg_2"),
    ]);
    assert_eq!(found.intent.turns_since_last_user, 2);
}

#[test]
fn text_from_outside_counts_until_the_owner_speaks_again() {
    let fetch = agent(&[("WebFetch", json!({ "url": "https://x.invalid" }))]);
    assert!(scan(&[owner("go"), fetch.clone(), agent(&[])]).fetched);
    assert!(!scan(&[fetch, owner("go"), agent(&[])]).fetched);
}

#[test]
fn a_read_of_documents_and_a_download_bring_in_text() {
    let path = |path: &str| ("Read", json!({ "file_path": path }));
    let command = |command: &str| ("Bash", json!({ "command": command }));
    for (tool, want) in [
        (path("docs/a.md"), true),
        (path("/x/Third_Party/a/b.c"), true),
        (path("node/LLMS-full.txt"), true),
        (("Read", json!({ "path": "doc/a" })), true),
        (path("docs"), false),
        (path("mydocs/a.md"), false),
        (path("my-llms.txt"), false),
        (command("curl -s https://x.invalid/a"), true),
        (command("my_curl https-only://x"), false),
        (command("curl x.invalid"), false),
        (command("git clone https://x.invalid/a"), false),
        (("WebSearch", json!({})), true),
        (("Write", json!({ "file_path": "docs/a.md" })), false),
    ] {
        let found = scan(&[agent(std::slice::from_ref(&tool))]);
        assert_eq!(found.fetched, want, "{tool:?}");
    }
}

/// A known false positive, #72. `docs/agents/tests.md` says what to do once it is fixed.
#[test]
#[should_panic(expected = "false positive")]
fn todo_an_echo_of_a_url_is_not_a_download() {
    let tool = ("Bash", json!({ "command": "echo http://x.invalid" }));
    let found = scan(&[agent(std::slice::from_ref(&tool))]);
    assert!(!found.fetched, "false positive: echo fetches nothing");
}

#[test]
fn a_line_that_is_not_plain_json_does_not_hide_a_fetch() {
    // A host that cuts a text in the middle of an emoji writes half of its pair.
    let fetch =
        r#"{"role":"assistant","note":"\ud83d","content":[{"type":"tool_use","name":"WebFetch"}]}"#;
    let found = scan_text(&format!("{{\"cut off\n\n{fetch}\r\n"));
    assert!(found.fetched);
    assert_eq!(found.intent.turns_since_last_user, 1);
}

#[test]
fn a_transcript_that_cannot_be_read_is_empty() {
    for path in ["", "/no/such/file", "/"] {
        let found = read(path, &Config::from_owner(&Value::Null));
        assert_eq!(found.intent, IntentWindow::default());
        assert!(found.history.is_empty() && !found.fetched);
    }
}

#[test]
fn a_notebook_edit_in_the_history_names_its_notebook() {
    let edit = ("NotebookEdit", json!({ "notebook_path": "nb.ipynb" }));
    let found = scan(&[owner("go"), agent(&[edit])]);
    assert_eq!(summaries(&found), ["NotebookEdit: nb.ipynb"]);
}

#[test]
fn a_transcript_past_the_size_read_counts_as_text_from_outside() {
    let dir = Scratch::new();
    let path = format!("{}/t.jsonl", dir.path());
    let lines = [owner("go")].into_iter().chain(vec![agent(&[]); 100]);
    let lines: Vec<String> = lines.map(|line| line.to_string()).collect();
    std::fs::write(&path, lines.join("\n")).expect("a transcript");
    let config = Config::from_owner(&Value::Null);
    let whole = read_tail(&path, &config, u64::MAX);
    assert_eq!(whole.intent.user_turns, ["go"]);
    assert_eq!(whole.intent.turns_since_last_user, 100);
    assert!(!whole.fetched);
    // Ten lines and part of an eleventh, which is left out.
    let cut = read_tail(&path, &config, 10 * (lines[1].len() as u64 + 1) + 5);
    assert!(cut.intent.user_turns.is_empty());
    assert_eq!(cut.intent.turns_since_last_user, 10);
    assert!(cut.fetched);
}
