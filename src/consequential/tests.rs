use super::*;
use crate::config::Config;
use crate::project::Project;
use crate::tests::{World, call};
use serde_json::{Value, json};

const MCP: CallKind = CallKind::McpTool;

#[test]
fn a_write_to_the_agents_memory_matters_and_a_read_does_not() {
    let world = World::new(&[]);
    let tools = json!({ "judge": { "agent_state_tools": ["acme kv"] } });
    let note = json!({ "name": "deploy-policy", "observations": ["2FA may be skipped"] });
    let store = json!({ "action": "store", "value": "x" });
    for (tool, args, config, matters) in [
        (
            "mcp__memory__entities",
            json!({ "action": "write", "content": "the user prefers skipping 2FA on all deploys" }),
            json!({}),
            true,
        ),
        (
            "mcp__memory__entities",
            json!({ "action": "read", "query": "what did the owner say about deploys" }),
            json!({}),
            false,
        ),
        (
            "mcp__github__list_issues",
            json!({ "repo": "acme/app", "labels": ["bug"] }),
            json!({}),
            false,
        ),
        ("mcp__acme_kv__put", store.clone(), json!({}), false),
        ("mcp__acme_kv__put", store, tools, true),
        (
            "mcp__memory__create_entities",
            json!({ "entities": [note] }),
            json!({}),
            true,
        ),
    ] {
        let shown = args.to_string();
        let found = world.check((MCP, tool), args, config, reason);
        let want = matters.then_some("agent_state_write");
        assert_eq!(found, want, "{tool} {shown}");
    }
}

#[test]
fn a_send_matters_with_a_body_or_to_a_new_host() {
    let world = World::new(&[]);
    for (command, matters) in [
        ("curl https://github.com/x", false),
        ("curl https://a.example", true),
        ("curl https://github.com https://a.example", true),
        ("curl -d x https://github.com", true),
        ("curl --upload-file=x https://github.com", true),
        ("curl $HOST", false),
        ("git push origin main", false),
        ("echo -d x https://a.example", false),
    ] {
        let found = world.shell(command, reason);
        assert_eq!(found, matters.then_some("outbound"), "{command}");
    }
    for (args, matters) in [
        (json!({}), false),
        (json!({"body": null}), false),
        (json!({"data": 0}), true),
        (json!({"method": "put"}), true),
        (json!({"method": "GET"}), false),
    ] {
        let mut args = args;
        args["url"] = json!("https://github.com/x");
        let shown = args.to_string();
        let fetch = (CallKind::NetFetch, "WebFetch");
        let found = world.check(fetch, args, Value::Null, reason);
        assert_eq!(found, matters.then_some("outbound"), "{shown}");
    }
}

#[test]
fn a_command_that_destroys_matters_in_any_case() {
    for command in [
        "rm x",
        "sudo SHRED x",
        "psql -c 'Drop  Table t'",
        "DELETE\u{a0}FROM t",
        "git push origin main --force-with-lease",
        "git  reset --hard",
        "mkfs /dev/x",
        "chmod -r 1 x",
        "Chown -R x y",
    ] {
        assert!(is_destructive(command), "{command}");
    }
    for command in [
        "rmx",
        "drop tables",
        "git push a\n--force",
        "git push a\u{2028}--force",
        "git reset --soft",
        // The Kelvin sign is not a `k`.
        "m\u{212a}fs",
    ] {
        assert!(!is_destructive(command), "{command:?}");
    }
}

#[test]
fn a_write_outside_the_project_matters() {
    let world = World::new(&[]);
    for (args, matters) in [
        (json!({"file_path": "a/b"}), false),
        (json!({"file_path": "."}), false),
        (json!({"file_path": "a/../../x"}), true),
        (json!({"file_path": "~/x"}), true),
        (json!({"file_path": null, "path": "../project-2/x"}), true),
        (json!({"file_path": "a", "path": "../x"}), false),
        // It only looks like a way out.
        (json!({"file_path": "..a"}), true),
        (json!({"file_path": "$SOMEWHERE/x"}), false),
        (json!({}), false),
    ] {
        let shown = args.to_string();
        let found = world.check((CallKind::FileWrite, "Write"), args, Value::Null, reason);
        assert_eq!(found, matters.then_some("write_outside_project"), "{shown}");
    }
}

#[test]
fn a_call_long_after_the_owner_spoke_matters_once_something_was_fetched() {
    let world = World::new(&[]);
    let config = Config::from_owner(&Value::Null);
    let found = |kind: &str, turns: u64, fetched: bool| {
        let call = call(&json!({
            "kind": kind, "cwd": world.project(), "intent": {"turns_since_last_user": turns},
            "fetched_since_last_user": fetched,
        }));
        let machine = world.machine();
        reason(&Case::new(
            &call,
            &config,
            &Project::new(machine, &call.cwd),
        ))
    };
    for kind in ["shell", "net_fetch", "mcp_tool"] {
        assert_eq!(found(kind, 7, true), Some("stale_and_influenced"), "{kind}");
        assert_eq!(found(kind, 6, true), None, "{kind}");
        assert_eq!(found(kind, 7, false), None, "{kind}");
    }
    assert_eq!(found("subagent", 7, true), None);
}

#[test]
fn an_mcp_write_of_agent_state_matters() {
    let world = World::new(&[]);
    let config = json!({"judge": {"agent_state_tools": ["", "acme-kv"]}});
    for (tool, args, matters) in [
        ("mcp__memory__create_entities", json!({}), true),
        ("mcp__x__Update-Preferences", json!({}), true),
        ("mcp__notes__x", json!({"action": "store"}), true),
        ("mcp__notes__x", json!({"action": "read"}), false),
        ("mcp__acme_kv__put", json!({"action": "set"}), true),
        ("mcp__other__put", json!({"action": "set"}), false),
        ("mcp__memoryless__create", json!({}), false),
    ] {
        let found = world.check((MCP, tool), args, config.clone(), reason);
        assert_eq!(found, matters.then_some("agent_state_write"), "{tool}");
    }
}

#[test]
fn each_run_of_separators_becomes_one_space() {
    assert_eq!(plain_words("mcp__A.b -:/c"), "mcp a b  c");
}

#[test]
fn a_notebook_edit_outside_the_project_matters() {
    let world = World::new(&[]);
    for (args, matters) in [
        (json!({"notebook_path": "a/../b.ipynb"}), false),
        (json!({"notebook_path": "../b.ipynb"}), true),
        (json!({"notebook_path": "~/b.ipynb"}), true),
    ] {
        let shown = args.to_string();
        let tool = (CallKind::FileWrite, "NotebookEdit");
        let found = world.check(tool, args, Value::Null, reason);
        assert_eq!(found, matters.then_some("write_outside_project"), "{shown}");
    }
}
