use super::*;
use crate::tests::Scratch;
use serde_json::json;

/// The settings in a state directory with this `config.json`, or with none.
fn load(file: Option<&[u8]>) -> Config {
    let scratch = Scratch::new();
    let home = scratch.path().to_owned();
    let machine = Machine::new(home.clone(), home, None, Default::default(), 0);
    if let Some(body) = file {
        std::fs::create_dir_all(&machine.glance_home).expect("a folder");
        let path = machine::resolve(&machine.glance_home, "config.json");
        std::fs::write(path, body).expect("a config");
    }
    Config::load(&machine)
}

#[test]
fn a_config_file_changes_only_the_settings_it_names_right() {
    let default = Config::from_owner(&Value::Null);
    assert_eq!(load(None), default);
    for file in [
        "{",
        "null",
        "[]",
        "42",
        r#"{"d2_agent_dir":"always_ask"}"#,
        r#"{"d2_agent_dir":null}"#,
        r#"{"d2_claude_dir":{"memory":"allow"}}"#,
    ] {
        assert_eq!(load(Some(file.as_bytes())), default, "{file}");
    }
    let file = json!({
        "intent_window_turns": 9,
        "d2_agent_dir": {
            "memory": "always_ask", "definitions": "always_ask", "settings": "ask_judge",
            "hooks": "allow", "other": "deny", "plugins": "ask_judge",
            "instructions": "nope", "launch": "allow",
        },
    });
    // `settings`, `other` and `launch` are no choices there, and `nope` is no answer.
    let read = json!({
        "intent_window_turns": 9,
        "d2_agent_dir": {
            "hooks": "allow", "definitions": "always_ask", "plugins": "ask_judge",
            "memory": "always_ask",
        },
    });
    let got = load(Some(file.to_string().as_bytes()));
    assert_eq!(got, Config::from_owner(&read));
    assert_ne!(got, default);
}

#[test]
fn d7_is_off_by_default() {
    assert!(
        !Config::from_owner(&Value::Null)
            .detectors
            .d7_viral_installer
    );
}

#[test]
fn a_value_of_the_wrong_type_keeps_the_default() {
    let odd =
        json!({"detectors": {"d2_selfwrite": "no"}, "max_writes_per_target": "9", "judge": 3});
    assert_eq!(Config::from_owner(&odd), Config::from_owner(&Value::Null));
}

#[test]
fn a_byte_that_is_not_text_keeps_the_other_settings() {
    let config = b"{\"note\": \"\xff\", \"detectors\": {\"d7_viral_installer\": true}}";
    assert!(load(Some(config)).detectors.d7_viral_installer);
}

#[test]
fn the_hook_time_limit_covers_the_steps_that_are_on() {
    let ms = |raw: Value| Config::from_owner(&raw).hook_timeout_ms;
    let offline = json!({ "judge": { "enabled": false }, "d5_registry_check": false });
    // 1 s offline, 1 s for `git remote -v`, 2 s for D5's lookups and `git log`, and 5 s
    // for the judge.
    assert_eq!(ms(json!({})), 9000);
    assert_eq!(ms(json!({ "hook_timeout_ms": 1 })), 9000);
    assert_eq!(ms(json!({ "hook_timeout_ms": 10_000 })), 10_000);
    assert_eq!(
        ms(json!({ "hook_timeout_ms": 1, "judge": { "timeout_ms": 9000 } })),
        13_000
    );
    assert_eq!(
        ms(json!({ "hook_timeout_ms": 1, "judge": { "enabled": false } })),
        4000
    );
    assert_eq!(
        ms(json!({ "hook_timeout_ms": 1, "detectors": { "d5_unowned_install": false } })),
        7000
    );
    for short in [json!(1), json!(0), json!(-1), json!(1999)] {
        let mut config = offline.clone();
        config["hook_timeout_ms"] = short.clone();
        assert_eq!(ms(config), 2000, "{short}");
    }
    let mut typo = offline;
    typo["hook_timeout_ms"] = json!("1");
    assert_eq!(ms(typo), 9000);
}

#[test]
fn the_hook_time_limit_ends_before_the_host_stops_the_hook() {
    let config = |raw: Value| Config::from_owner(&raw);
    assert_eq!(HOOK_TIMEOUT_MAX_MS, 14_000);
    for long in [json!(60_000), json!(u64::MAX)] {
        let config = config(json!({ "hook_timeout_ms": long }));
        assert_eq!(config.hook_timeout_ms, 14_000);
    }
    // 14 s, less 1 s offline, 1 s for `git remote -v` and 2 s for D5.
    let slow_judge = config(json!({ "judge": { "timeout_ms": 60_000 } }));
    assert_eq!(slow_judge.judge.timeout_ms, JUDGE_TIMEOUT_MAX_MS);
    assert_eq!(JUDGE_TIMEOUT_MAX_MS, 10_000);
    assert_eq!(slow_judge.hook_timeout_ms, 14_000);
}
