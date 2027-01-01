use super::*;

/// What the value in `text` looks like once it is written out again.
fn read(text: &str) -> String {
    parse(text).expect(text).to_string()
}

#[test]
fn ordinary_json_is_not_copied() {
    let text = r#"{"a":[1,0.5,"x\n😀"],"b":null}"#;
    assert!(matches!(readable(text), Cow::Borrowed(_)));
    assert_eq!(read(text), "{\"a\":[1,0.5,\"x\\n\u{1F600}\"],\"b\":null}");
}

#[test]
fn half_a_surrogate_pair_is_a_replacement_character() {
    for (text, want) in [
        (r#""\ud800""#, "\"\u{fffd}\""),
        (r#""a\uDFFFb""#, "\"a\u{fffd}b\""),
        (r#""\ud83d😀""#, "\"\u{fffd}\u{1F600}\""),
        (r#""\ud800\\udc00""#, "\"\u{fffd}\\\\udc00\""),
        (r#""\\ud800""#, r#""\\ud800""#),
        (r#"["\ud800"]"#, "[\"\u{fffd}\"]"),
    ] {
        assert_eq!(read(text), want, "{text}");
    }
}

#[test]
fn keys_that_differ_only_in_half_a_pair_stay_apart() {
    let text =
        r#"{"\ud800":1,"\udbff" :2,"\ufffd":3,"RAW":4,"RAWd800":5,"RAWfffd":6,"\ud83d\ude00":7}"#;
    assert_eq!(
        read(&text.replace("RAW", "\u{fffd}")),
        "{'Xd800':1,'Xdbff':2,'Xfffd':4,'Xfffdd800':5,'Xfffdfffd':6,'\u{1F600}':7}"
            .replace('\'', "\"")
            .replace('X', "\u{fffd}")
    );
}

#[test]
fn a_number_that_is_too_large_stays_a_number() {
    for (text, want) in [
        ("1e999", "1e+308"),
        ("[-1e999]", "[-1e+308]"),
        ("1e-999", "0.0"),
        ("12345678901234567890", "12345678901234567890"),
    ] {
        assert_eq!(read(text), want, "{text}");
    }
}

#[test]
fn of_two_equal_keys_the_last_value_wins_in_the_first_place() {
    assert_eq!(read(r#"{"a":1,"b":2,"a":3}"#), r#"{"a":3,"b":2}"#);
}

#[test]
fn text_below_the_deepest_level_is_kept_in_one_list() {
    let nest = |inner: &str, levels| format!("{}{inner}{}", "[".repeat(levels), "]".repeat(levels));
    let inner = r#"{"a" : [ "b", {"c": 1e999}, [], true ], "\ud800": {}}"#;
    assert_eq!(
        read(&nest("[7]", MAX_DEPTH - 1)),
        nest("[7]", MAX_DEPTH - 1)
    );
    assert_eq!(
        read(&nest(inner, MAX_DEPTH)),
        nest(
            "[\"a\",\"b\",\"c\",1e+308,true,\"\u{fffd}d800\"]",
            MAX_DEPTH
        )
    );
    // A level that closes and opens again starts a new list.
    assert_eq!(
        read(&nest("[[1]],[[2]]", MAX_DEPTH)),
        nest("[1],[2]", MAX_DEPTH)
    );
}

#[test]
fn a_million_levels_do_not_overflow_the_stack() {
    for (open, close) in [("[", "]"), (r#"{"k":"#, "}")] {
        let text = format!("{}1{}", open.repeat(1_000_000), close.repeat(1_000_000));
        assert!(parse(&text).is_some());
        assert!(parse(&open.repeat(1_000_000)).is_none());
    }
}

#[test]
fn what_javascript_refuses_is_refused() {
    for text in [
        "",
        " ",
        "xx",
        "{",
        "[1,]",
        "{a:1}",
        "'a'",
        "01",
        "1.",
        ".5",
        "+1",
        "NaN",
        "Infinity",
        "\"a",
        r#""\x""#,
        r#""\u12""#,
        "\"\\",
        "1 2",
        "\u{feff}{}",
        "\"\n\"",
        "é",
        "[1é]",
        "\"\\é",
    ] {
        assert_eq!(parse(text), None, "{text:?}");
    }
}
