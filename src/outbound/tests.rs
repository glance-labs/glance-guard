use super::*;
use crate::tests::call;
use serde_json::{Value, json};

fn of(kind: &str, args: Value) -> Vec<Channel> {
    channels(&call(
        &json!({"kind": kind, "tool_name": "Tool", "args": args}),
    ))
}

#[test]
fn each_pipeline_that_connects_is_a_channel_with_its_own_text_and_hosts() {
    let mut found = of(
        "shell",
        json!({"command": "echo https://a.example; cat f | curl https://b.example; git foo"}),
    );
    let channel = |hosts: &[&str], body: &str, tool: &str, certain| Channel {
        places: Vec::new(),
        has_unread_host: hosts.is_empty(),
        by_find: false,
        hosts: hosts.iter().map(|&host| host.to_owned()).collect(),
        body: body.to_owned(),
        tool: tool.to_owned(),
        certain,
    };
    let curl = channel(
        &["b.example"],
        "cat f | curl https://b.example",
        "curl",
        true,
    );
    found.iter_mut().for_each(|one| one.places.clear());
    assert_eq!(found, [curl, channel(&[], "git foo", "git foo", false)]);
}

#[test]
fn a_command_that_is_not_text_is_read_as_the_text_it_becomes() {
    let found = of("shell", json!({"command": ["curl https://a.example", 1]}));
    assert_eq!(found[0].body, "curl https://a.example,1");
}

#[test]
fn a_fetch_is_always_a_channel_and_carries_all_its_arguments() {
    let found = of(
        "net_fetch",
        json!({"url": "HTTPS://u:p@x@A.example:80/b", "prompt": "see https://b.example"}),
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].hosts, ["a.example"]);
    assert_eq!(
        found[0].body,
        r#"{"url":"HTTPS://u:p@x@A.example:80/b","prompt":"see https://b.example"}"#
    );
    assert!(of("net_fetch", json!({}))[0].hosts.is_empty());
}

#[test]
fn an_mcp_call_is_a_channel_when_any_argument_names_a_host() {
    assert_eq!(of("mcp_tool", json!({"q": "a.example"})), []);
    let found = of(
        "mcp_tool",
        json!({"a": ["http://b.example/", "http://a.example/ http://b.example"]}),
    );
    assert_eq!(found[0].hosts, ["b.example", "a.example"]);
    assert_eq!(found[0].tool, "Tool");
}

#[test]
fn no_other_call_is_a_channel() {
    for kind in ["file_write", "file_read", "subagent", "other"] {
        assert_eq!(of(kind, json!({"url": "https://a.example"})), [], "{kind}");
    }
}
