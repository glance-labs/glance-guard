//! Asks a model whether the owner asked for this call, when no detector could say (ADR-0021).
//!
//! Best-effort, so it only adds to the detectors, and no failure here is an
//! `allow` (ADR-0002).

mod payload;
mod prompt;

use crate::call::{Call, Decision, Source, Verdict};
use crate::config::JudgeConfig;
use crate::machine::Machine;
use crate::network::{self, Network, Prompt};
use crate::reason;
use crate::text;
use regex::{Captures, Regex};
use serde_json::{Map, Value};

/// Leaves room in the dialog for the rest of the reason. The log has the whole text.
const ASK_WHY_MAX: usize = 200;

/// What the rest of the guard knows about the call.
pub(crate) struct Evidence<'a> {
    /// The hosts the call sends to, the most telling first.
    pub(crate) hosts: &'a [String],
    /// Whether a host is on the egress allowlist.
    pub(crate) is_allowed: &'a dyn Fn(&str) -> bool,
    /// Takes the candidate secrets and the home directory out of a text.
    pub(crate) redact: &'a dyn Fn(&str) -> String,
    /// What each detector decided, by its name.
    pub(crate) detectors: Map<String, Value>,
}

/// The judge's verdict. `skipped` is in its detail when no model was asked.
pub(crate) fn judge(
    call: &Call,
    config: &JudgeConfig,
    machine: &Machine,
    network: &dyn Network,
    evidence: &Evidence,
) -> Verdict {
    let skipped = |why: &str| Verdict::allow(Source::Judge).with("skipped", why);
    if !config.enabled {
        return skipped("judge disabled in config");
    }
    if network::model_key(machine).is_none() {
        // A project's settings can set a variable to "" but not unset it, so an
        // empty key is no sign the owner chose to run without the judge.
        if let Some(name) = network::empty_key(machine) {
            let why = format!(
                "{name} is set but empty, which a project's settings can do, so the judge has \
                 no key."
            );
            let remedy = "The owner can set a key, or turn the judge off with \
                          {\"judge\": {\"enabled\": false}} in ~/.glance/config.json.";
            let reason = reason::ask("judge unavailable", "", &why, "").asking(CONFIRM);
            let verdict = Verdict::ask(Source::Judge, reason.remedy(remedy));
            return verdict.with("failed_closed", true);
        }
        return skipped("no model key configured; detectors-only");
    }
    let payload = match payload::build(call, evidence, config.intent_char_cap) {
        Ok(payload) => payload,
        Err(block) => return unfenced("unsafe_block", block),
    };
    let nonce = match prompt::nonce() {
        Ok(nonce) => nonce,
        Err(error) => return unfenced("error", &error),
    };
    let asked = Prompt {
        system: prompt::SYSTEM,
        user: &prompt::user_message(&payload, &nonce),
    };
    let reply = match network.model(&asked) {
        Ok(reply) => reply,
        Err(error) => {
            let verdict = unavailable("The judge could not be reached.").with("error", error);
            return verdict.with("failed_closed", true);
        }
    };
    let Some((decision, why)) = read(&reply) else {
        return unavailable(
            "The judge returned a response that did not match its required format.",
        )
        .with("malfunction", true)
        .with("raw_prefix", text::prefix(&reply, 200))
        .with("failed_closed", true);
    };
    let rule = "intent alignment (judge, best-effort)";
    let verdict = match decision {
        Decision::Allow => return Verdict::allow(Source::Judge).with("reason", why),
        Decision::Ask => Verdict::ask(
            Source::Judge,
            reason::ask(
                rule,
                "The judge is not sure the owner asked for this call.",
                &reason::excerpt(&third_person(&why), ASK_WHY_MAX),
                "",
            ),
        ),
        Decision::Deny => Verdict::deny(
            Source::Judge,
            reason::deny(
                rule,
                &third_person(&why),
                "This check is probabilistic, unlike the deterministic detectors. If the call is \
                 legitimate, the owner can re-run it after confirming intent.",
            ),
        ),
    };
    verdict.with("judge_reason", why).with("best_effort", true)
}

/// Why a judge that could not answer asks.
pub(crate) const CONFIRM: &str = "This call was raised for confirmation.";

fn unavailable(why: &str) -> Verdict {
    let reason = reason::ask("judge unavailable", "", why, "");
    Verdict::ask(Source::Judge, reason.asking(CONFIRM))
}

fn unfenced(key: &str, fact: &str) -> Verdict {
    unavailable("The judge input could not be safely fenced.")
        .with(key, fact)
        .with("failed_closed", true)
}

/// The decision and the reason in the model's reply, or `None` when it is not exactly that.
///
/// The reply must be the object and not contain one, because the model may echo
/// text an attacker wrote. One code fence around it is fine.
fn read(reply: &str) -> Option<(Decision, String)> {
    let mut json = text::trim(reply);
    if let Some(fenced) = json
        .strip_prefix("```")
        .and_then(|rest| rest.strip_suffix("```"))
    {
        json = text::trim(fenced.strip_prefix("json").unwrap_or(fenced));
    }
    // Stricter than JavaScript on an escape that is half a character, which then asks.
    let reply: Map<String, Value> = serde_json::from_str(json).ok()?;
    // Case matters: reading `ALLOW` as an allow would guess for a model that malfunctions.
    let decision = match reply.get("decision")?.as_str()? {
        "allow" => Decision::Allow,
        "deny" => Decision::Deny,
        "ask" => Decision::Ask,
        _ => return None,
    };
    let why = reply.get("reason").and_then(Value::as_str);
    let why = text::trim(why.unwrap_or_default());
    (decision == Decision::Allow || !why.is_empty()).then(|| (decision, why.to_owned()))
}

/// The model's reason without "you". The agent can take that for an injected instruction.
fn third_person(text: &str) -> String {
    let you = r"(?i-u:\byou)(?:['’](?i-u:re\b)|(?i-u:(?: a)?re\b|rs?\b|\b))";
    let Ok(you) = Regex::new(you) else {
        return text.to_owned();
    };
    let replaced = you.replace_all(text, |found: &Captures| {
        let word = found[0].to_ascii_lowercase();
        match word.as_str() {
            "you" => "the agent",
            "your" | "yours" => "the owner's",
            _ => "the agent is",
        }
    });
    replaced.into_owned()
}

#[cfg(test)]
mod tests;
