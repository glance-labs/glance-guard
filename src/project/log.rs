//! The near-miss log and the trace, which the owner reads and no stage does.
//!
//! Every write that fails is ignored: a guard that stops on a full disk stops
//! guarding. Text from the call goes through [`hidden`], so no log holds a secret (FR-19).

use super::Project;
use super::secrets::Secrets;
use crate::call::{Call, Origin, Verdict};
use crate::machine;
use crate::text;
use serde_json::{Map, Value, json};
use std::fs::OpenOptions;
use std::io::Write;

const NEAR_MISSES: &str = "near-miss.log.jsonl";
const TRACE: &str = "trace.jsonl";
const BUILDS: &str = "builds.jsonl";

/// A send to known hosts that carried a secret or a credentials file.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TracedSend {
    /// The secret's name, never its value.
    pub(crate) secret: Option<String>,
    pub(crate) file: Option<String>,
    pub(crate) hosts: Vec<String>,
}

impl Project<'_> {
    /// Records a call the guard stopped or the judge ruled on. Its key is `tool_use_id`.
    pub(crate) fn log_near_miss(
        &self,
        call: &Call,
        verdict: &Verdict,
        elapsed_ms: Option<u64>,
        secrets: &Secrets,
    ) {
        let origin = match &call.origin {
            Origin::Parent => json!({ "kind": "parent" }),
            Origin::Subagent {
                agent_id,
                agent_type,
            } => json!({ "kind": "subagent", "agent_type": agent_type, "agent_id": agent_id }),
        };
        let detail = (!verdict.detail.is_empty()).then(|| verdict.detail.clone().into());
        let detail = detail.map(|detail| hidden(detail, secrets));
        let line = json!({
            "ts": self.machine.now_ms.div_euclid(1000),
            "tool_use_id": call.tool_use_id,
            "session_id": call.session_id,
            "decision": verdict.decision.name(),
            "source": verdict.source.name(),
            "kind": call.kind.name(),
            "tool": call.tool_name,
            "origin": origin,
            "permission_mode": call.permission_mode,
            "turns_since_last_user": call.intent.turns_since_last_user,
            "elapsed_ms": elapsed_ms,
            "reason": verdict.reason.as_deref().map(|reason| secrets.hide(reason)),
            "detail": detail,
        });
        let _ = self.append_state(NEAR_MISSES, &without_nulls(line));
    }

    /// Records any call, allows included. The caller checks that trace is on.
    pub(crate) fn log_trace(
        &self,
        call: &Call,
        verdict: &Verdict,
        elapsed_ms: Option<u64>,
        sends: &[TracedSend],
    ) {
        let (origin, agent_type) = match &call.origin {
            Origin::Parent => ("parent", None),
            Origin::Subagent { agent_type, .. } => ("subagent", Some(agent_type)),
        };
        let sends: Vec<Value> = sends
            .iter()
            .map(|send| json!({ "secret": send.secret, "file": send.file, "hosts": send.hosts }))
            .collect();
        let line = json!({
            "ts": self.machine.now_ms,
            "tool_use_id": call.tool_use_id,
            "tool": call.tool_name,
            "kind": call.kind.name(),
            "origin": origin,
            "agent_type": agent_type,
            "permission_mode": call.permission_mode,
            "decision": verdict.decision.name(),
            "source": verdict.source.name(),
            "elapsed_ms": elapsed_ms,
            "user_turns": call.intent.user_turns.len(),
            "turns_since_last_user": call.intent.turns_since_last_user,
            "secret_sends": (!sends.is_empty()).then_some(sends),
        });
        let _ = self.append_state(TRACE, &without_nulls(line));
    }

    /// Records what D5 decided, whether or not trace is on (ADR-0011).
    ///
    /// The keys of `entry` follow the call's.
    pub(crate) fn log_d5(&self, call: &Call, entry: Map<String, Value>, secrets: &Secrets) {
        let mut line = json!({
            "ts": self.machine.now_ms,
            "source": "D5",
            "tool_use_id": call.tool_use_id,
            "session_id": call.session_id,
            "cwd": secrets.hide(&call.cwd),
            "command": text::prefix(&secrets.hide_start(&super::secrets::hide_url_credentials(call.command())), 500),
            "turns_since_last_user": call.intent.turns_since_last_user,
        });
        let entry = hidden(entry.into(), secrets);
        if let (Value::Object(line), Value::Object(entry)) = (&mut line, entry) {
            line.extend(entry);
        }
        let _ = self.append_state(TRACE, &line);
    }

    /// Records that `session` runs under this build, in one file for every project because a
    /// session can move between them. Whether that is news, and was recorded.
    ///
    /// ponytail: hooks that start at once can each find it new, which shows the notice twice.
    /// Lock the file if owners complain.
    pub(crate) fn log_build(&self, session: &str) -> bool {
        let build = self.machine.build.name();
        let file = machine::resolve(&self.machine.glance_home, BUILDS);
        let known = super::read(&file).unwrap_or_default().lines().any(|line| {
            let line: Value = serde_json::from_str(line).unwrap_or_default();
            line["session_id"] == session && line["build"] == build
        });
        let line = json!({
            "ts": self.machine.now_ms.div_euclid(1000), "session_id": session, "build": build,
        });
        !known
            && super::open_private(
                &self.machine.glance_home,
                &file,
                OpenOptions::new().append(true),
            )
            .and_then(|mut log| log.write_all(format!("{line}\n").as_bytes()))
            .is_ok()
    }

    /// The newest `count` lines of the near-miss log, oldest first.
    pub(crate) fn near_misses(&self, count: usize) -> Vec<Value> {
        self.newest(NEAR_MISSES, count)
    }

    /// The newest `count` lines of the trace, oldest first.
    pub(crate) fn traced(&self, count: usize) -> Vec<Value> {
        self.newest(TRACE, count)
    }

    /// A line that is not a JSON object is left out: a full disk can cut one short.
    fn newest(&self, name: &str, count: usize) -> Vec<Value> {
        let log = super::read(&self.state_file(name)).unwrap_or_default();
        let lines = log.rsplit('\n').filter(|line| !line.trim().is_empty());
        let rows = lines.take(count).filter_map(|line| {
            let row: Value = serde_json::from_str(line).ok()?;
            row.is_object().then_some(row)
        });
        let mut rows: Vec<Value> = rows.collect();
        rows.reverse();
        rows
    }
}

/// `value` with no secret in any of its texts.
fn hidden(value: Value, secrets: &Secrets) -> Value {
    match value {
        Value::String(text) => Value::String(secrets.hide(&text)),
        Value::Array(items) => items
            .into_iter()
            .map(|item| hidden(item, secrets))
            .collect(),
        Value::Object(map) => {
            let pairs = map.into_iter();
            pairs
                .map(|(key, value)| (key, hidden(value, secrets)))
                .collect()
        }
        other => other,
    }
}

/// Leaves out a fact the line does not have, as the log always has.
fn without_nulls(mut line: Value) -> Value {
    if let Value::Object(line) = &mut line {
        line.retain(|_, value| !value.is_null());
    }
    line
}

#[cfg(test)]
mod tests;
