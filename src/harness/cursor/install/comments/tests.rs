use super::*;
use serde_json::json;

/// The guard's hook is `"us"` here, and every other value is someone else's.
fn edit(text: &str, adds: bool) -> Option<String> {
    let new_hook = adds.then(|| json!("us"));
    let events: &[&str] = if adds { &["a", "b"] } else { &[] };
    let mut want: Map<String, Value> =
        serde_json::from_slice(&without_comments(text.as_bytes())).expect("JSON");
    if adds {
        want.entry("version").or_insert(json!(1));
        let hooks = want.entry("hooks").or_insert(Value::Null);
        for event in events {
            if hooks[*event].is_null() {
                hooks[*event] = json!([]);
            }
        }
    }
    for list in want["hooks"].as_object_mut().expect("hooks").values_mut() {
        list.as_array_mut()
            .expect("a list")
            .retain(|hook| hook != "us");
        list.as_array_mut()
            .expect("a list")
            .extend(new_hook.clone());
    }
    edit_hooks(text, |hook| hook == "us", new_hook.as_ref(), events, &want)
}

#[test]
fn hooks_are_added_and_removed_and_every_comment_stays() {
    let comment = Regex::new(r"/\*.*?\*/|//.*").expect("a pattern");
    let comments = |text: &str| -> Vec<String> {
        let found = comment.find_iter(text);
        found.map(|it| it.as_str().to_owned()).collect()
    };
    let hooks = [
        r#"["x", /* 1 */ "y" /* 2 */]"#,
        r#"["us", /* 1 */ "x" /* 2 */]"#,
        r#"["x" /* 1 */, "us" /* 2 */]"#,
        r#"["x", /* 1 */"us"/* 2 */,/* 3 */"y"]"#,
        r#"["us" /* , */, "x", "us", "us" /* 2, */]"#,
        r#"["us" /* 1 */, "us" /* 2 */]"#,
        "[ // 1, ]\n /* 2 */ ]",
        "[\"x\" // 1, \"us\"\n, \"us\" // 2 é\n]",
    ];
    for list in hooks {
        let text =
            format!("// top\n{{\"version\": 1, \"hooks\": {{\"a\": {list}, \"b\": []}}}} // end\n");
        for adds in [true, false] {
            let edited = edit(&text, adds).unwrap_or_else(|| panic!("{adds} {list}"));
            assert_eq!(comments(&edited), comments(&text), "{edited}");
        }
    }
}

#[test]
fn what_the_file_lacks_is_added() {
    for text in [
        "{} // c",
        "{\"version\": 1 /* c */}",
        "{\"hooks\": null} // c",
        "{\"hooks\": { /* c */ }}",
        "{\"hooks\": {\"a\": null}} // c",
    ] {
        assert!(
            edit(text, true).is_some_and(|it| it.contains('c')),
            "{text}"
        );
    }
}

#[test]
fn an_edit_that_cursor_would_misread_is_not_made() {
    let text = "{\"version\": 1, \"hooks\": {\"a\": []}} // c";
    let hook = json!("https://a.test");
    let want = json!({ "version": 1, "hooks": { "a": [hook] } });
    let want = want.as_object().expect("an object");
    assert_eq!(edit_hooks(text, |_| false, Some(&hook), &["a"], want), None);
}
