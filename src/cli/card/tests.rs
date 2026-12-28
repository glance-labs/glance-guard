use super::*;
use serde_json::json;

fn row() -> Value {
    json!({
        "ts": 1_700_000_123, "decision": "deny", "source": "D2", "tool": "Bash",
        "origin": { "kind": "subagent", "agent_type": "Explore" }, "permission_mode": "default",
        "turns_since_last_user": 1, "elapsed_ms": 4,
        "reason": "a write to\nthe settings file that Claude Code reads its hooks from, which it loads",
    })
}

#[test]
fn a_card_shows_the_lines_own_values() {
    let want = "\
┌──────────────────────────────────────────────────────────────────┐
│  👀🔴  BLOCKED   glance guard                      22:15:23 UTC  │
│                                                                  │
│  Bash                                                  rule: D2  │
│                                                                  │
│  a write to the settings file that Claude Code reads its hooks   │
│  from, which it loads                                            │
│                                                                  │
│  subagent:Explore  ·  default  ·  1 turn since you spoke  ·  4ms │
│                                                                  │
└──────────────────────────────────────────────────────────────────┘";
    assert_eq!(card(&row(), false), want);
}

#[test]
fn color_changes_nothing_but_the_codes() {
    let mut plain = String::new();
    let colored = card(&row(), true);
    let mut parts = colored.split('\x1b');
    plain.push_str(parts.next().unwrap_or_default());
    for part in parts {
        plain.push_str(part.split_once('m').expect("a whole code").1);
    }
    assert_eq!(plain, card(&row(), false));
    assert!(colored.contains(BLOOD));
}

#[test]
fn a_missing_value_is_left_out() {
    let card = card(&json!({ "decision": "ask", "kind": "shell" }), false);
    assert_eq!(card.lines().count(), 6);
    assert!(card.contains("👀  ASKED") && card.contains("│  shell "));
    assert!(!card.contains("UTC") && !card.contains("rule:"));
}

#[test]
fn a_call_the_judge_skipped_says_so() {
    let mut row = json!({ "decision": "allow", "tool": "Bash", "source": "judge" });
    assert!(card(&row, false).contains("rule: judge  │"));
    row["judge_skipped"] = json!("judge disabled in config");
    assert!(card(&row, false).contains("rule: judge (skipped)  │"));
}

#[test]
fn a_compact_line_has_the_reason_unless_the_call_was_allowed() {
    let mut row = row();
    let line = "2023-11-14 22:15:23  deny  D2        Bash           subagent:Explore";
    assert!(compact(&row).starts_with(&format!("{line}\n        a write to the settings")));
    row["reason"] = json!("x ".repeat(200));
    let (_, why) = compact(&row)
        .split_once('\n')
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .expect("two lines");
    assert_eq!(why.len(), 8 + 160);
    row["decision"] = json!("allow");
    assert_eq!(compact(&row).lines().count(), 1);
}

#[test]
fn a_time_is_the_calendars() {
    for (seconds, want) in [
        (0, "1970-01-01 00:00:00"),
        (951_782_399, "2000-02-28 23:59:59"),
        (951_782_400, "2000-02-29 00:00:00"),
        (951_868_800, "2000-03-01 00:00:00"),
        (4_107_542_399, "2100-02-28 23:59:59"),
        (4_107_542_400, "2100-03-01 00:00:00"),
        (1_735_689_599, "2024-12-31 23:59:59"),
        (-1, "1970-01-01 00:00:00"),
        (i64::MAX, "9999-12-31 23:59:59"),
    ] {
        assert_eq!(date_time(seconds), want);
    }
}

#[test]
fn color_is_for_a_terminal_unless_the_owner_says_otherwise() {
    let wants = |env: &[(&str, &str)], terminal| {
        let env = env.iter().map(|(k, v)| (k.to_string(), v.to_string()));
        let machine = Machine::new("/h".into(), "/".into(), None, env.collect(), 0);
        wants_color(&machine, terminal)
    };
    let term = ("TERM", "xterm");
    assert!(wants(&[term], true));
    assert!(!wants(&[term], false));
    assert!(!wants(&[("TERM", "dumb")], true));
    assert!(!wants(&[term, ("NO_COLOR", "1")], true));
    assert!(wants(&[term, ("NO_COLOR", "")], true));
    assert!(wants(
        &[("TERM", "dumb"), ("GLANCE_FORCE_COLOR", "1")],
        false
    ));
    assert!(!wants(
        &[("NO_COLOR", "1"), ("GLANCE_FORCE_COLOR", "1")],
        true
    ));
}

#[test]
fn a_logged_value_cannot_drive_the_terminal() {
    let mut row = row();
    row["tool"] = json!("\u{1b}]0;owned\u{7}Bash");
    row["origin"]["agent_type"] = json!("\u{1b}[2J");
    row["reason"] = json!("why\u{9b}31m");
    for shown in [card(&row, false), compact(&row)] {
        assert!(!shown.contains(['\u{1b}', '\u{7}', '\u{9b}']), "{shown:?}");
        assert!(shown.contains("\u{fffd}]0;owned\u{fffd}Bash"), "{shown:?}");
    }
    row["tool"] = json!("Bash\rALLOW\nok\u{202e}gnp\u{61c}\u{2060}\u{feff}\u{ad}\u{e0041}");
    for shown in [card(&row, false), compact(&row)] {
        assert!(
            shown.contains("Bash ALLOW ok\u{fffd}gnp\u{fffd}\u{fffd}\u{fffd}\u{fffd}\u{fffd}"),
            "{shown:?}"
        );
    }
}
