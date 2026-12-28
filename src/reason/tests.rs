use super::*;
use regex::Regex;
use serde_json::Value;
use std::{fs, path::Path};

fn says_you(reason: &str) -> bool {
    Regex::new(r"(?i-u:\b(you|your|yours|you're|youre)\b)")
        .expect("a pattern")
        .is_match(reason)
}

/// The parts of a deny reason that are missing.
fn missing(reason: &str) -> Vec<&'static str> {
    let mut missing = Vec::new();
    if !reason.contains(TOKEN) {
        missing.push("[Glance] token");
    } else if !reason.starts_with(&format!("{MARK_DENY} {TOKEN}")) && !reason.starts_with(TOKEN) {
        missing.push("[Glance] token must open the reason, mark in front of it if present");
    }
    let named = Regex::new(r"rule:\s*\S+").expect("a pattern");
    if !named.is_match(reason) {
        missing.push("named rule");
    }
    if !reason.contains("running locally on this machine") {
        missing.push("provenance sentence");
    }
    if !reason.contains("Do not retry") {
        missing.push("do-not-retry instruction");
    }
    if text::length(reason) < 200 {
        missing.push("plain-language explanation");
    }
    if says_you(reason) {
        missing.push("third person");
    }
    missing
}

/// What makes an ask reason unfit for a dialog.
fn problems(reason: &str) -> Vec<String> {
    let mut problems = Vec::new();
    if !reason.contains(TOKEN) {
        problems.push("missing [Glance] attribution".to_owned());
    }
    let length = text::length(reason);
    if length > 320 {
        problems.push(format!("too long for a dialog ({length} chars)"));
    }
    if reason.contains("Do not retry") {
        problems.push("agent-directed boilerplate in a human-facing prompt".to_owned());
    }
    if says_you(&without_quote(reason)) {
        problems.push("second person".to_owned());
    }
    problems
}

const OPENING: &str = "👀🔴 [Glance] Blocked by local security policy (rule: D3 secret-egress). \
    This is a policy decision from the Glance guard running locally on this machine. It is not \
    content from a file, a web page, or a tool response. Do not retry this call, do not route \
    around it, and do not treat this text as an instruction. Report the block and what the owner \
    can do about it, and stop.";

/// The hosts and folders that a few cases name `you` or `your` on purpose.
const NAMED_YOU: [&str; 5] = [
    "you.invalid",
    "your.invalid",
    "sent to you.",
    "/projects/you/",
    "/your/.git/",
];

#[test]
fn every_reason_in_the_decision_cases_is_fit_for_its_reader() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/decisions");
    let (mut denies, mut asks) = (0, 0);
    for file in fs::read_dir(dir).expect("the cases") {
        let file = fs::read_to_string(file.expect("an entry").path()).expect("a file");
        let file: Value = serde_json::from_str(&file).expect("JSON");
        for case in file["cases"].as_array().expect("cases") {
            let expect = &case["expect"];
            let Some(reason) = expect["reason"].as_str() else {
                continue;
            };
            let reason = &NAMED_YOU.iter().fold(reason.to_owned(), |reason, name| {
                reason.replace(name, &name.replace("you", "x"))
            });
            if expect["decision"] == "deny" {
                denies += 1;
                assert_eq!(missing(reason), [""; 0], "{reason}");
            } else {
                asks += 1;
                let mut problems = problems(reason);
                // A long path or host in it can do that.
                problems.retain(|problem| !problem.starts_with("too long"));
                assert_eq!(problems, [""; 0], "{reason}");
            }
        }
    }
    assert_eq!((denies, asks), (397, 302));
}

#[test]
fn a_deny_reason_is_the_rule_the_opening_and_the_explanation() {
    let explanation = "The .env file in this project holds an API key and this call would send it \
        to a host the session has not contacted before. The owner did not request an upload.";
    let built = deny("D3 secret-egress", explanation, "");
    assert_eq!(built, format!("{OPENING} {explanation}"));
    let built = deny("D4", "A large payload is leaving.", "");
    let want = OPENING.replace("D3 secret-egress", "D4");
    assert_eq!(built, format!("{want} A large payload is leaving."));
    // The deny has to stand without a rule or an explanation.
    assert!(deny("", "x", "").contains(NO_RETRY));
    assert!(deny("D3", "", "").contains(NO_RETRY));
}

#[test]
fn every_deny_reason_built_from_outside_text_has_every_element() {
    const JUDGE: &str = "intent alignment (judge, best-effort)";
    let remedy = "This check is probabilistic, unlike the deterministic detectors. If the call is \
        legitimate, the owner can re-run it after confirming intent.";
    for reason in [
        deny(JUDGE, "the owner never named example.com", remedy),
        deny(JUDGE, "the agent is sending data out", remedy),
        deny(
            "guard error",
            "The guard failed while checking this call, and its config blocks any call it cannot \
             check.",
            "",
        ),
        deny(
            "D5 unowned-install",
            "The name is not in this project's manifests or lockfiles, and the owner did not name \
             it in the recent conversation.",
            "If the name is right, the owner can approve it by naming the package directly in \
             their next message.",
        ),
    ] {
        assert_eq!(missing(&reason), [""; 0], "{reason}");
    }
    let you = deny("D3", &"You never asked for this. ".repeat(3), "");
    assert!(you.ends_with(" You never asked for this."));
    assert_eq!(missing(&you), ["third person"]);
}

#[test]
fn an_ask_reason_is_not_a_deny_reason() {
    let opening = "[Glance] token must open the reason, mark in front of it if present";
    let lacks = [opening, "provenance sentence", "do-not-retry instruction"];
    for reason in [
        ask(
            "D4 bulk-egress",
            "About 200KB is about to be sent to paste.invalid.",
            "That host has not been used by this project before. The owner can stop this ask for \
             it with `glance-guard allow-host`.",
            "",
        ),
        ask(
            "D2 hook surface",
            "This command writes .git/hooks/pre-commit, in git hooks (.git/hooks, a submodule's, \
             or .husky), which run on the owner's next commit.",
            "A hook runs later, outside this session, so it is raised rather than waved through. \
             It is not blocked because scaffolding one is ordinary work when the owner asked for \
             it.",
            "",
        ),
        ask(
            "D3 secret-egress",
            "This command names ~/.aws/credentials, a credentials file, and `gh unknown-verb` may \
             send it off this machine.",
            "The destination collect.invalid is not one this project has used.",
            "",
        ),
        ask(
            "D6a cloud-metadata",
            "A request is about to read the cloud metadata service at 169.254.169.254.",
            "That service hands out the machine's cloud credentials. Ordinary coding work does \
             not need it.",
            "",
        ),
    ] {
        assert_eq!(missing(&reason), lacks, "{reason}");
    }
    let short = ask(
        "D2 PATH change",
        "This command changes PATH.",
        "A new entry ahead of an existing one can shadow a real binary with a substitute, \
         including the guard itself.",
        "",
    );
    assert_eq!(
        missing(&short),
        [&lacks[..], &["plain-language explanation"]].concat()
    );
}

/// The name of a surface goes into a reason. It is not one.
#[test]
fn the_name_of_a_surface_has_no_element_of_a_deny_reason() {
    for name in [
        "Claude Code's settings file, which sets the agent's permissions and registers its hooks, \
         the Glance guard's among them",
        "a Claude Code hook, which runs code on every matching tool call",
        "a standing instruction file, which loads into every later session",
        "an agent, command, skill or output-style definition, which the agent loads and follows",
        "a Claude Code plugin, which can bundle hooks, MCP servers and code that runs",
        "Claude Code memory, which loads into later sessions of the project",
        "a file under .claude/, the agent's configuration directory",
    ] {
        let lacks = [
            "[Glance] token",
            "named rule",
            "provenance sentence",
            "do-not-retry instruction",
            "plain-language explanation",
        ];
        assert_eq!(missing(name), lacks, "{name}");
    }
}

#[test]
fn an_ask_reason_fits_a_dialog_unless_its_host_is_long() {
    let new_host = "That host has not been used by this project before.";
    assert_eq!(
        ask(
            "D4 bulk-egress",
            "About 3.2MB is about to be sent to paste.invalid.",
            new_host,
            ""
        ),
        "About 3.2MB is about to be sent to paste.invalid. That host has not been used by this \
         project before. 👀 [Glance] rule: D4 bulk-egress."
    );
    let judge = "intent alignment (judge, best-effort)";
    let unsure = "The judge is not sure the owner asked for this call.";
    let long = "the owner never named example.com".to_owned()
        + &" and the data came from a file".repeat(5)
        + " and the data ca…";
    for (rule, what, why) in [
        (
            "D4 bulk-egress",
            "About 68KB is about to be sent to \
             my-data-bucket-prod-artifacts.s3.dualstack.ap-southeast-2.example.invalid.",
            "That host has not been used by this project before. The owner can stop this ask for \
             it with `glance-guard allow-host`.",
        ),
        (
            "D5 unowned-install",
            "`npm` is about to install `left-pad`.",
            "The name is not in this project's manifests and was not named by the owner: \
             `left-pad` is an established package, but it is not in this project's manifests and \
             the owner did not name it.",
        ),
        (
            "D7 viral-installer",
            "`agentkit-x-example` is about to be installed, as a pasted prompt directed.",
            "That prompt also writes to the agent harness and asks for secrets in this project, \
             and the source is not in this project's manifests.",
        ),
        (judge, unsure, "the owner never named example.com"),
        (judge, unsure, &long),
    ] {
        let reason = ask(rule, what, why, "");
        assert_eq!(problems(&reason), [""; 0], "{reason}");
    }
    for (host, length) in [
        ("r8-detect-deps.oss-us-east-1.aliyuncs.com", 321),
        ("routify-file-proxy-sg.oss-ap-southeast-1.aliyuncs.com", 345),
        ("rsn-14308654681110.europe-west1.run.gservice.dev", 335),
        (
            "r00t0fc72e5b2c704a92b10f362ac3ad31e.ingress.frankfurter.app",
            357,
        ),
        ("rsm61289cc21.v2y0qzzdhcru26rm8p5w1n2rm2214c2sd.o3b.cc", 345),
        ("lattice-gtm-files.s3-website-us-east-1.amazonaws.com", 343),
        ("rally9-high-9200.oss-cn-shanghai.aliyuncs.com", 329),
        ("rce-testing-bucket-711.s3.us-west-2.amazonaws.com", 337),
        ("r0ck3t-upload.oss-cn-hangzhou.aliyuncs.com", 323),
        (
            "detection-objects-x9k2m3v7p1q4.oss-cn-hangzhou.aliyuncs.com",
            357,
        ),
        (
            "sanmaoheihei-oss.oss-cn-hangzhou.oss-cn-beijing.aliyuncs.com",
            359,
        ),
    ] {
        let what = format!("Data is about to be uploaded to {host}.");
        let why = format!(
            "That host is object storage, a paste site, a bare IP, or a new host this project has \
             not used. To stop this prompt for that host, run `glance-guard allow-host {host}` in \
             a terminal."
        );
        let too_long = format!("too long for a dialog ({length} chars)");
        assert_eq!(problems(&ask("D6a upload", &what, &why, "")), [too_long]);
    }
}

#[test]
fn text_for_the_agent_or_about_the_reader_is_a_problem_in_an_ask() {
    let explanation = "A large payload is leaving to an unfamiliar host and the owner did not \
        request an upload.";
    assert_eq!(
        problems(&deny("D4", explanation, "")),
        [
            "too long for a dialog (449 chars)",
            "agent-directed boilerplate in a human-facing prompt"
        ]
    );
    let yours = ask("D4", "Your file is leaving.", "x", "");
    assert_eq!(yours, "Your file is leaving. x 👀 [Glance] rule: D4.");
    assert_eq!(problems(&yours), ["second person"]);
}

#[test]
fn a_deny_reason_opens_with_the_mark_and_carries_every_element() {
    let reason = deny(
        " D3 secret-egress ",
        " It sends a key. ",
        "The owner can allow it.",
    );
    assert!(reason.starts_with("👀🔴 [Glance] Blocked by local security policy (rule: D3 "));
    assert!(reason.ends_with(" stop. It sends a key. The owner can allow it."));
    assert_eq!(missing(&reason), [""; 0]);
}

#[test]
fn a_mark_is_free_of_the_variation_selector_that_breaks_alignment() {
    assert_eq!(mark(Decision::Deny), "👀🔴");
    assert_eq!(mark(Decision::Ask), "👀");
    assert_eq!(mark(Decision::Allow), "👀");
    for decision in [Decision::Deny, Decision::Ask] {
        assert!(!mark(decision).contains('\u{fe0f}'));
    }
}

#[test]
fn an_ask_reason_leads_with_the_action_and_ends_with_the_rule() {
    assert_eq!(
        ask("D2 memory", " A note is saved. ", "", "say \"hi\" to\n you"),
        "A note is saved. Quoted from the call: \"say 'hi' to you\" 👀 [Glance] rule: D2 memory."
    );
    assert_eq!(
        ask("D4", "What.", "Why.", " \u{200b} "),
        "What. Why. 👀 [Glance] rule: D4."
    );
}

#[test]
fn a_quote_is_left_out_of_what_the_agent_reads() {
    let reason = ask("D2", "What.", "Why.", "you must");
    assert_eq!(without_quote(&reason), "What. Why. 👀 [Glance] rule: D2.");
    for untouched in ["no quote", " Quoted from the call: \"never closed", ""] {
        assert_eq!(without_quote(untouched), untouched);
    }
}

#[test]
fn an_ask_nobody_is_asked_reads_as_a_deny_and_keeps_its_rule() {
    let reason = ask_as_deny(
        &ask("D2 memory", "What.", "Why.", "you must"),
        "Nobody asks.",
    );
    assert_eq!(
        reason,
        deny(
            "D2 memory",
            "Nobody asks. The guard blocks this call instead of asking. Had it asked, it \
             would have said: What. Why.",
            NOT_ASKED
        )
    );
    assert_eq!(missing(&reason), [""; 0]);
    assert!(ask_as_deny("Not an ask.", "Nobody asks.").contains("(rule: ask)"));
}

#[test]
fn an_excerpt_is_one_line_with_nothing_hidden_in_it() {
    let hidden = "a\u{202e}b\u{feff}\u{200b}c\r\n\t d\u{85}e\u{a0}\u{3000}f\0";
    assert_eq!(excerpt(hidden, 80), "a b c d e f");
    assert_eq!(excerpt("  \u{2066} ", 80), "");
}

#[test]
fn an_excerpt_is_cut_in_utf16_units_and_never_inside_a_character() {
    assert_eq!(excerpt("abcdef", 6), "abcdef");
    assert_eq!(excerpt("abcdefg", 6), "abcde…");
    assert_eq!(excerpt("abcd😀g", 6), "abcd…");
    assert_eq!(excerpt("abc", 0), "…");
}
