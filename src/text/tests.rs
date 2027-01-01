use super::*;
use serde_json::json;

#[test]
fn lengths_and_cuts_count_utf16_units() {
    assert_eq!(length("a👀b"), 4);
    assert_eq!(prefix("a👀b", 3), "a👀");
    assert_eq!(prefix("a👀b", 2), "a", "a character is never cut in half");
    assert_eq!(prefix("abc", 9), "abc");
}

#[test]
fn trimming_follows_javascript() {
    assert_eq!(trim("\u{feff}\u{a0} x \n"), "x");
    assert_eq!(trim("\u{85}x"), "\u{85}x");
}

#[test]
fn a_pattern_takes_javascripts_spaces_also_when_it_is_spread_out() {
    for source in [r"^a\sb$", r"(?x) ^ a \s b $", r"(?x) ^ a [=\s] b $"] {
        let pattern = pattern(source);
        assert!(pattern.is_match("a b") && pattern.is_match("a\u{feff}b"));
        assert!(!pattern.is_match("a\u{85}b"), "{source}");
    }
    assert!(pattern(r"\ba\b").is_match("éaé"), "`é` is in no word");
}

#[test]
fn json_text_is_what_javascript_writes() {
    let parsed = |text: &str| json(&serde_json::from_str(text).expect("JSON"));
    for (read, written) in [
        ("[1.0, -0.0, -0, 1e3, 2.5E+5]", "[1,0,0,1000,250000]"),
        (
            "[0.000001, 1e-7, -1.5e-9, 5e-324]",
            "[0.000001,1e-7,-1.5e-9,5e-324]",
        ),
        (
            "[1e20, 1e21, -1.5e300]",
            "[100000000000000000000,1e+21,-1.5e+300]",
        ),
        (
            "[9007199254740993, 18446744073709551615, 123456789012345678901]",
            "[9007199254740992,18446744073709552000,123456789012345680000]",
        ),
        // Keys that are array indexes come first, and `01` is not one.
        (
            r#"{"b": 1, "10": {"a": null, "0": []}, "01": true, "2": "", "4294967295": {}}"#,
            r#"{"2":"","10":{"0":[],"a":null},"b":1,"01":true,"4294967295":{}}"#,
        ),
        (
            r#"{"\u2028\u0000": "\u001F\u007f\b\f\n\r\t\"\\\/é👀"}"#,
            "{\"\u{2028}\\u0000\":\"\\u001f\u{7f}\\b\\f\\n\\r\\t\\\"\\\\/é👀\"}",
        ),
    ] {
        assert_eq!(parsed(read), written);
    }
    let object = json!({"b": [1, {"1": 2, "0": 3}], "a": "x"});
    assert_eq!(
        json_object(object.as_object().expect("an object")),
        json(&object)
    );
}

#[test]
fn a_value_as_a_string_is_what_javascript_makes_of_it() {
    for (value, text) in [
        (json!("a\"b"), "a\"b"),
        (json!(true), "true"),
        (json!(1.0), "1"),
        (
            json!(["curl", null, ["a", 2], {}]),
            "curl,,a,2,[object Object]",
        ),
        (json!([]), ""),
        (json!({"a": 1}), "[object Object]"),
    ] {
        assert_eq!(string(&value), text);
    }
}

#[test]
fn unique_keeps_the_first_of_each_item_in_its_original_order() {
    assert_eq!(unique(["b", "a", "b", "c", "a"]), ["b", "a", "c"]);
    assert_eq!(unique(Vec::<String>::new()), Vec::<String>::new());
}
