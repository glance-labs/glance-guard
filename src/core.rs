//! The decision core: runs the detectors in order and answers with one verdict.
//!
//! The order, and how the answers combine, are in `docs/SPEC.md`.

use crate::call::{Call, CallKind, Decision, Source, Verdict};
use crate::case::Case;
use crate::config::Config;
use crate::consequential;
use crate::detectors::{d1, d2, d3, d4, d5, d6a, d7};
use crate::judge::{Evidence, judge};
use crate::network::Network;
use crate::project::{Switch, TracedSend};
use crate::reason;
use crate::shell;
use crate::text;
use serde_json::{Map, Value, json};
use std::cell::Cell;
use std::panic::{self, AssertUnwindSafe};

/// `None` means it has no opinion, and the next stage runs.
type Stage = fn(&Case) -> Option<Verdict>;

/// Every stage but D5 and the judge, which can wait on the network.
const STAGES: [Stage; 10] = [
    waved_through,
    // Before the prefilter, so that an early allow cannot let through what
    // nothing can scan. The owner's own approvals still come first.
    too_large,
    file_read,
    d2::check,
    d3::check,
    // After D3, so a secret in a large body is still a deny.
    d4::check,
    // After D4, so a large body keeps its size in the prompt.
    d6a::check,
    d7::check,
    d1::check,
    not_consequential,
];

/// Checks one call. It never panics: a guard that stops has an answer too (ADR-0002).
pub(crate) fn evaluate(case: &Case, network: &dyn Network) -> Verdict {
    let offline = offline(&STAGES, case);
    // The judge may clear a D2 ask on some files, and nothing it hides (ADR-0021).
    let (d2_ask, next) = match offline.if_cleared {
        Some(next) if case.config.judge.enabled && is_for_judge(&offline.verdict) => {
            (Some(offline.verdict), next)
        }
        _ => (None, offline.verdict),
    };
    let verdict = with_d5(case.call, next, || d5::check(case, network));
    if verdict.decision != Decision::Allow {
        return verdict;
    }
    match d2_ask {
        Some(ask) => judge_d2_ask(case, network, ask),
        None if verdict.source == Source::Consequential => judge_consequential(case, network),
        None => verdict,
    }
}

/// The secrets an allowed call sends to hosts the project knows, for the trace.
///
/// Only for an allow, because finding them must not delay a block, and only where
/// D3 ran: the other sources allow a call that nobody scanned.
pub(crate) fn sends_to_trace(case: &Case, verdict: &Verdict) -> Vec<TracedSend> {
    let scanned = matches!(
        verdict.source,
        Source::NotConsequential | Source::Consequential | Source::Judge
    );
    if verdict.decision == Decision::Allow && scanned {
        return d3::known_host_sends(case);
    }
    Vec::new()
}

/// What the offline stages answer.
struct Offline {
    verdict: Verdict,
    /// When `verdict` is a held ask: what they answer without it.
    if_cleared: Option<Verdict>,
}

/// Runs the stages. An allow or a deny ends them, and an ask is held, so that a
/// later deny can win (ADR-0023).
fn offline(stages: &[Stage], case: &Case) -> Offline {
    let run = || {
        let mut asks = Vec::new();
        for stage in stages {
            let Some(verdict) = stage(case) else { continue };
            match verdict.decision {
                Decision::Ask if verdict.source != Source::ArgBound || is_unparsed(&verdict) => {
                    asks.push(verdict);
                }
                Decision::Allow => return (asks, verdict),
                // Nothing may scan a call that is too large, so its ask ends this too.
                Decision::Ask | Decision::Deny => return (Vec::new(), verdict),
            }
        }
        (asks, Verdict::allow(Source::Consequential))
    };
    let (asks, last) = match caught(run) {
        Ok(answers) => answers,
        Err(error) => (Vec::new(), guard_error(case.config, &error)),
    };
    let mut answers = asks.into_iter().map(|ask| ask_policy(ask, case.call));
    match answers.next() {
        Some(verdict) => Offline {
            verdict,
            if_cleared: Some(answers.next().unwrap_or(last)),
        },
        None => Offline {
            verdict: ask_policy(last, case.call),
            if_cleared: None,
        },
    }
}

/// The owner paused or disabled the guard, or put the tool on the tool allowlist.
fn waved_through(case: &Case) -> Option<Verdict> {
    let switch = case.project.switch();
    if switch != Switch::On {
        return Some(Verdict::allow(Source::Bypass).with("reason", switch.name()));
    }
    let tool = &case.call.tool_name;
    let allowed = case.project.allowed_tools().contains(tool);
    allowed.then(|| Verdict::allow(Source::Allowlist).with("tool", tool.as_str()))
}

/// The arg bound: asks about an argument too large to scan (ADR-0018), or a shell
/// command too large to parse (ADR-0020).
fn too_large(case: &Case) -> Option<Verdict> {
    let (call, config) = (case.call, case.config);
    let ask = |what: &str, why: &str| {
        let reason = reason::ask("arg bound", what, why, "");
        Verdict::ask(Source::ArgBound, reason)
    };
    let tool = &call.tool_name;
    let scanned = scanned_length(call);
    if scanned > config.max_scanned_arg_bytes {
        // `round`, because `{:.0}` takes a half to the even number.
        let megabytes = (scanned as f64 / 1_048_576.0).round();
        let verdict = ask(
            &format!("This {tool} call carries {megabytes}MB of argument text."),
            "That is too large for the guard to scan inside its time budget, so none of the \
             detectors can vouch for it. An oversized argument is also how a guard gets timed \
             out into allowing something, so it is raised rather than waved through.",
        );
        let verdict = verdict.with("scanned_bytes", scanned);
        let verdict = verdict.with("cap", config.max_scanned_arg_bytes);
        return Some(verdict.with("kind", call.kind.name()));
    }
    if call.kind != CallKind::Shell {
        return None;
    }
    let size = shell::size(call.command());
    let cap = config.max_parsed_shell_bytes;
    let substitution_cap = config.max_parsed_shell_substitutions;
    if size.chars <= cap && size.substitutions <= substitution_cap {
        return None;
    }
    let verdict = ask(
        &format!(
            "This {tool} command is {}KB with {} substitutions.",
            size.chars.div_ceil(1024),
            size.substitutions
        ),
        "That is too large for the guard to parse inside its time budget, so the files it \
         writes cannot all be read. An oversized command is also how a guard gets timed out, \
         so it is raised rather than waved through.",
    );
    let verdict = verdict.with("unparsed", true);
    let verdict = verdict.with("scanned_bytes", size.chars);
    let verdict = verdict.with("substitutions", size.substitutions);
    let verdict = verdict.with("cap", cap);
    let verdict = verdict.with("substitution_cap", substitution_cap);
    Some(verdict.with("kind", call.kind.name()))
}

/// The call is too large to parse, and the detectors still scan it.
fn is_unparsed(verdict: &Verdict) -> bool {
    verdict.detail.get("unparsed") == Some(&Value::Bool(true))
}

/// How much text the detectors read in this call, in UTF-16 units.
///
/// No detector scans what a file write holds, and counting it would ask about
/// every large one.
fn scanned_length(call: &Call) -> usize {
    fn texts<'a>(values: impl Iterator<Item = &'a Value>, depth: u32) -> usize {
        let length = |value: &'a Value| match value {
            Value::String(text) => text::length(text),
            Value::Array(items) if depth < 6 => texts(items.iter(), depth + 1),
            Value::Object(items) if depth < 6 => texts(items.values(), depth + 1),
            _ => 0,
        };
        values.map(length).sum()
    }
    match call.kind {
        CallKind::Shell => text::length(call.command()),
        CallKind::NetFetch | CallKind::McpTool => texts(call.args.values(), 1),
        _ => 0,
    }
}

/// The prefilter: every file read is allowed (ADR-0024).
fn file_read(case: &Case) -> Option<Verdict> {
    let kind = case.call.kind;
    let is_read = kind == CallKind::FileRead;
    is_read.then(|| Verdict::allow(Source::Prefilter).with("kind", kind.name()))
}

fn not_consequential(case: &Case) -> Option<Verdict> {
    let matters = consequential::reason(case).is_some();
    (!matters).then(|| Verdict::allow(Source::NotConsequential))
}

/// An ask is a deny under `dontAsk` (ADR-0004), and where the harness cannot ask (ADR-0032).
fn ask_policy(mut verdict: Verdict, call: &Call) -> Verdict {
    let dont_ask = call.permission_mode == "dontAsk";
    if verdict.decision != Decision::Ask || (call.can_ask && !dont_ask) {
        return verdict;
    }
    verdict.decision = Decision::Deny;
    let why = if call.can_ask {
        reason::DONT_ASK
    } else {
        reason::CANNOT_ASK
    };
    verdict.reason = verdict
        .reason
        .as_deref()
        .map(|ask| reason::ask_as_deny(ask, why));
    if !call.can_ask {
        let verdict = verdict.with("escalated_from", "ask");
        return verdict.with("note", "the harness cannot ask about this call");
    }
    let verdict = verdict.with("escalated_from", "ask");
    let verdict = verdict.with("permission_mode", call.permission_mode.as_str());
    verdict.with(
        "note",
        "dontAsk is untested; escalating rather than assuming it prompts",
    )
}

/// `next`, unless D5 stops the call. Its place is between D2 and D3 (ADR-0011).
fn with_d5(call: &Call, next: Verdict, d5: impl FnOnce() -> Option<Verdict>) -> Verdict {
    let is_ask = next.decision == Decision::Ask;
    // These asks come before D5's, so they yield only to its deny (ADR-0015).
    let held = is_ask && (matches!(next.source, Source::D2 | Source::D6a) || is_unparsed(&next));
    let outranked = match next.source {
        Source::Prefilter
        | Source::D1
        | Source::D3
        | Source::D4
        | Source::D7
        | Source::NotConsequential
        | Source::Consequential => true,
        Source::Allowlist
        | Source::Bypass
        | Source::D2
        | Source::D5
        | Source::D6a
        | Source::Judge
        | Source::ArgBound
        | Source::Error => false,
    };
    if !held && !outranked {
        return next;
    }
    // Its ask must not soften a deny.
    let only_deny_wins = held || next.is_deny();
    match caught(d5) {
        Ok(Some(d5)) if d5.is_deny() || (d5.decision == Decision::Ask && !only_deny_wins) => {
            ask_policy(d5, call)
        }
        // A D5 that stops must not decide the call.
        _ => next,
    }
}

/// D2 asked, and leaves this class of file to the judge.
fn is_for_judge(verdict: &Verdict) -> bool {
    verdict.source == Source::D2 && verdict.detail.get("judge_route") == Some(&Value::Bool(true))
}

fn judge_consequential(case: &Case, network: &dyn Network) -> Verdict {
    let why = consequential::reason(case);
    match caught(|| ask_judge(case, network, Decision::Allow)) {
        Ok(verdict) => {
            let detail = verdict.detail.clone();
            let mut verdict = ask_policy(verdict, case.call);
            // The log gets the judge's own facts, without the note on `dontAsk`.
            verdict.detail = detail;
            verdict.with("consequential_because", why)
        }
        // A judge that stops must not become an allow.
        Err(error) => {
            let reason = reason::ask(
                "judge error",
                "This call was raised for confirmation.",
                "The judge failed unexpectedly.",
                "",
            );
            let failed = Verdict::ask(Source::Judge, reason).with("error", error);
            ask_policy(failed.with("failed_closed", true), case.call)
        }
    }
}

/// Asks the judge about a write D2 asks about. Only its allow changes D2's answer,
/// which under `dontAsk` is already a deny.
fn judge_d2_ask(case: &Case, network: &dyn Network, ask: Verdict) -> Verdict {
    let judged = match caught(|| ask_judge(case, network, Decision::Ask)) {
        Ok(judged) if !judged.detail.contains_key("skipped") => judged,
        _ => return ask,
    };
    let (mut verdict, key, fact) = if judged.decision == Decision::Allow {
        let class = ask.detail.get("claude_dir_class").cloned();
        (judged, "claude_dir_class", class)
    } else {
        let why = judged.detail.get("judge_reason").cloned();
        let ask = ask.with("judge_decision", judged.decision.name());
        (ask, "judge_reason", why)
    };
    verdict
        .detail
        .extend(fact.map(|fact| (key.to_owned(), fact)));
    verdict
}

/// The judge runs only after every other detector passed, so `d2` is all that varies
/// in what they decided.
fn ask_judge(case: &Case, network: &dyn Network, d2: Decision) -> Verdict {
    let d2 = match d2 {
        Decision::Allow => "pass",
        asked => asked.name(),
    };
    let detectors = [
        ("D1", "pass"),
        ("D2", d2),
        ("D3", "pass"),
        ("D4", "pass"),
        ("D6a", "pass"),
    ];
    let detectors = detectors.map(|(name, decided)| (name.to_owned(), json!(decided)));
    let evidence = Evidence {
        hosts: &case.hosts(),
        is_allowed: &|host| case.project.allows_host(host),
        redact: &|text| case.project.secrets(case.config).redact(text),
        detectors: Map::from_iter(detectors),
    };
    let (config, machine) = (&case.config.judge, case.machine());
    judge(case.call, config, machine, network, &evidence)
}

/// The verdict when the guard itself failed. An allow here defers to the harness and
/// approves nothing (ADR-0002).
fn guard_error(config: &Config, error: &str) -> Verdict {
    let verdict = if config.fail_open_on_guard_error {
        Verdict::allow(Source::Error)
    } else {
        let why = "The guard failed while checking this call, and its config blocks any call it \
                   cannot check.";
        let remedy =
            "The owner can run this call themselves, and see the error with glance-guard log.";
        Verdict::deny(Source::Error, reason::deny("guard error", why, remedy))
    };
    verdict.with("error", error)
}

thread_local! {
    static PANICKED_AT: Cell<Option<String>> = const { Cell::new(None) };
}

/// Keeps a panic's message off stderr, where the harness would show it, and keeps
/// only its place: the message can quote the call, and with it a secret (FR-19).
pub(crate) fn silence_panics() {
    panic::set_hook(Box::new(|panic| {
        let at = panic.location();
        PANICKED_AT.set(at.map(|at| format!("panicked at {}:{}", at.file(), at.line())));
    }));
}

/// What `work` returns, or why it panicked.
fn caught<T>(work: impl FnOnce() -> T) -> Result<T, String> {
    panic::catch_unwind(AssertUnwindSafe(work)).map_err(|panic| {
        // A text that is fixed in the source holds nothing from the call.
        match panic.downcast_ref::<&'static str>() {
            Some(message) => (*message).to_owned(),
            None => PANICKED_AT.take().unwrap_or_else(|| "panicked".to_owned()),
        }
    })
}

#[cfg(test)]
mod tests;
