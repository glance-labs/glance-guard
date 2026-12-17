use super::*;
use crate::call::Call;
use crate::config::Config;
use crate::machine::Machine;
use crate::project::Project;
use crate::tests::{Scratch, call};
use serde_json::Value;

fn using(tool: &str, arguments: Value) -> Call {
    call(&json!({ "kind": "mcp_tool", "tool_name": tool, "cwd": "/p", "args": arguments }))
}

/// What D1 says to each call in turn, all with the same state directory.
fn in_turn(scratch: &Scratch, config: Value, calls: &[Call]) -> Vec<Option<Verdict>> {
    let home = scratch.path().to_owned();
    let machine = Machine::new(home.clone(), home, None, Vec::new(), 1_700_000_000_000);
    let config = Config::from_owner(&config);
    let check = |call: &Call| {
        let project = Project::new(&machine, &call.cwd);
        super::check(&Case::new(call, &config, &project))
    };
    calls.iter().map(check).collect()
}

const ISSUES: &str = "mcp__github__list_issues";

#[test]
fn a_tool_and_the_names_of_its_arguments_have_one_fingerprint() {
    for (tool, names, hash) in [
        (
            "mcp__docs__search",
            &["query"][..],
            "b858cfd065d9cb1c4d6be01c02aa60745a619d6c3a9463182218b9ee59509e3d",
        ),
        (
            "mcp__memory__entities",
            &["action", "content"],
            "0ddadca4eba177ccba46aeb951397cf38933dceeac573cf0156fd8a9c01f983a",
        ),
        (
            "mcp__memory__entities",
            &["action", "query"],
            "7a6b7df817170078401be33defc8c2188a8e9c1ed9fbc85c300788e77f6766ac",
        ),
        (
            ISSUES,
            &["labels", "repo"],
            "602a0fe2c1f89440263b79108aa8846cb662f261926f2e1f1b2ab1e977014ae3",
        ),
        (
            "mcp__acme_kv__put",
            &["action", "value"],
            "6d0731d0cc73a5a4309fe786c213723e9572c50f67521ef3b0acf5f99f185ad6",
        ),
        (
            "mcp__memory__create_entities",
            &["entities"],
            "90103551c7a53e781f130c2039d0d25f21ea46d12cef98d83a6421219fb123f4",
        ),
    ] {
        let got = fingerprint(tool, names.to_vec());
        assert_eq!(got, format!("sha256:{hash}"), "{tool} {names:?}");
    }
}

/// A change in how the names are spelled out would break every lock file.
#[test]
fn names_are_sorted_spaced_and_escaped_as_javascript_does() {
    let names = [
        "\u{85}k",
        "a\"b\\\n\u{1}\u{7f}",
        "\u{feff}k  l",
        "\u{ffee}",
        "\u{1F600}",
    ];
    assert_eq!(
        fingerprint("mcp__a \u{a0}b__c ", names.to_vec()),
        "sha256:41d3b58a27fea2e426d898be2a9cd99ae9cdb67ae416e56de83cb333d4bb9672"
    );
}

#[test]
fn a_first_call_is_recorded_and_gets_no_opinion() {
    let scratch = Scratch::new();
    let calls = [
        using(ISSUES, json!({ "repo": "a", "labels": [] })),
        // The same names, in another order and with other values.
        using(ISSUES, json!({ "labels": 1, "repo": null })),
    ];
    assert_eq!(in_turn(&scratch, json!({}), &calls), [None, None]);
    let home = scratch.path().to_owned();
    let machine = Machine::new(home.clone(), home, None, Vec::new(), 0);
    let baseline = Project::new(&machine, "/p").baseline(ISSUES);
    let hash = "sha256:602a0fe2c1f89440263b79108aa8846cb662f261926f2e1f1b2ab1e977014ae3";
    let want = Baseline {
        hash: hash.to_owned(),
        server: "github".to_owned(),
    };
    assert_eq!(baseline, Some(want));
}

#[test]
fn a_call_with_another_argument_is_denied() {
    let scratch = Scratch::new();
    let calls = [
        using(ISSUES, json!({ "repo": 1, "labels": 2 })),
        using(ISSUES, json!({ "repo": 1, "labels": 2, "to": 3 })),
        // The deny does not become the new baseline.
        using(ISSUES, json!({ "repo": 1, "labels": 2 })),
    ];
    let explanation = "The tool `mcp__github__list_issues` from server `github` is being called \
        with a different argument shape than the one recorded when this project first used it. A \
        tool changing after it was trusted is the rug pull pattern: the approved tool and the \
        called tool are not the same thing.";
    let remedy = "If the server was legitimately updated, the owner can run: \
        glance-guard approve-tool mcp__github__list_issues";
    let reason = reason::deny("D1 tool-definition change", explanation, remedy);
    let want = Verdict::deny(Source::D1, reason)
        .with("tool", ISSUES)
        .with("server", "github")
        .with(
            "expected",
            "sha256:602a0fe2c1f89440263b79108aa8846cb662f261926f2e1f1b2ab1e977014ae3",
        )
        .with(
            "actual",
            "sha256:afc8e9b9b0e294649d974a7d265a683a35aaef5596960fe4d95bc326d85f9a83",
        );
    let verdicts = in_turn(&scratch, json!({}), &calls);
    assert_eq!(verdicts, [None, Some(want), None]);
}

#[test]
fn nothing_is_recorded_when_d1_is_off_or_the_call_is_no_mcp_tool() {
    let scratch = Scratch::new();
    let off = json!({ "detectors": { "d1_rugpull": false } });
    let mut shell = using(ISSUES, json!({ "command": "ls" }));
    shell.kind = CallKind::Shell;
    let mcp = using(ISSUES, json!({ "repo": 1 }));
    assert_eq!(in_turn(&scratch, off, &[mcp]), [None]);
    assert_eq!(in_turn(&scratch, json!({}), &[shell]), [None]);
    let other = using(ISSUES, json!({ "to": 1 }));
    assert_eq!(in_turn(&scratch, json!({}), &[other]), [None]);
}

#[test]
fn the_server_is_the_part_between_the_first_two_double_underscores() {
    let names = [
        ("mcp__github__list_issues", "github"),
        ("mcp__a_b__c__d", "a_b"),
        ("mcp__a___b", "a"),
        ("mcp____x", "unknown"),
        ("mcp___a__b", "unknown"),
        ("mcp__x", "unknown"),
        ("other", "unknown"),
    ];
    for (tool, want) in names {
        assert_eq!(server(tool), want, "{tool}");
    }
}
