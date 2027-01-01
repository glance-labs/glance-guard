use super::*;
use crate::tests::Scratch;
use serde_json::json;

/// Every user line is the owner's, for what the reader does in any harness.
const DIALECT: Dialect = Dialect {
    owner: |entry| (*field(entry, "role") == "user").then(|| text(field(entry, "content"))),
    kind_of: |_| CallKind::Other,
};

const ANY_OWNER_TEXT: &str = "<any text the owner typed>";

fn owner_says(text: &str) -> Value {
    json!({ "message": { "role": "user", "content": text } })
}

fn agent_turn() -> Value {
    json!({ "message": { "role": "assistant", "content": [] } })
}

fn scan_text(text: &str) -> Transcript {
    let dir = Scratch::new();
    let path = format!("{}/t.jsonl", dir.path());
    std::fs::write(&path, text).expect("a transcript");
    read(&path, &Config::from_owner(&Value::Null), &DIALECT)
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
fn a_transcript_that_cannot_be_read_is_empty() {
    for path in ["", "/no/such/file", "/"] {
        let found = read(path, &Config::from_owner(&Value::Null), &DIALECT);
        assert_eq!(found.intent, IntentWindow::default());
        assert!(found.history.is_empty() && !found.fetched);
    }
}

#[test]
fn a_transcript_past_the_size_read_counts_as_text_from_outside() {
    let dir = Scratch::new();
    let path = format!("{}/t.jsonl", dir.path());
    let lines = [owner_says(ANY_OWNER_TEXT)]
        .into_iter()
        .chain(vec![agent_turn(); 100]);
    let lines: Vec<String> = lines.map(|line| line.to_string()).collect();
    std::fs::write(&path, lines.join("\n")).expect("a transcript");
    let config = Config::from_owner(&Value::Null);
    let whole = read_tail(&path, &config, &DIALECT, u64::MAX);
    assert_eq!(whole.intent.user_turns, [ANY_OWNER_TEXT]);
    assert_eq!(whole.intent.turns_since_last_user, 100);
    assert!(!whole.fetched);
    // Ten lines and part of an eleventh, which is left out.
    let cut = read_tail(
        &path,
        &config,
        &DIALECT,
        10 * (lines[1].len() as u64 + 1) + 5,
    );
    assert!(cut.intent.user_turns.is_empty());
    assert_eq!(cut.intent.turns_since_last_user, 10);
    assert!(cut.fetched);
}

#[test]
fn a_long_session_keeps_only_the_last_calls() {
    let call = |n: usize| {
        let read =
            json!({ "type": "tool_use", "name": "Read", "input": { "path": n.to_string() } });
        json!({ "message": { "role": "assistant", "content": [read] } })
    };
    let lines: Vec<String> = [owner_says(ANY_OWNER_TEXT)]
        .into_iter()
        .chain((0..100).map(call))
        .map(|line| line.to_string())
        .collect();
    let found = scan_text(&lines.join("\n"));
    assert_eq!(found.history.len(), HISTORY_MAX);
    assert_eq!(found.history[0].summary, "Read: 60");
    assert_eq!(found.intent.turns_since_last_user, 100);
}

#[test]
fn a_message_is_cut_well_past_what_the_judge_is_shown() {
    let kept = 2000 + SECRET_ROOM;
    let found = scan_text(&owner_says(&"é".repeat(kept + 1)).to_string());
    assert_eq!(found.intent.user_turns, ["é".repeat(kept)]);
}

#[test]
fn a_line_that_is_not_plain_json_does_not_hide_a_fetch() {
    // A harness that cuts a text in the middle of an emoji writes half of its pair.
    let fetch =
        r#"{"role":"assistant","note":"\ud83d","content":[{"type":"tool_use","name":"WebFetch"}]}"#;
    let found = scan_text(&format!("{{\"cut off\n\n{fetch}\r\n"));
    assert!(found.fetched);
    assert_eq!(found.intent.turns_since_last_user, 1);
}
