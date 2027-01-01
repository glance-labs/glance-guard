//! D1: an MCP tool that is not called the way it was when the project first used it (ADR-0022).
//!
//! The harness does not say how a tool is defined, so this compares the tool's
//! name and argument names. It approves nothing: a first call is recorded and
//! gets no opinion, so that the judge can still stop it.

use crate::call::{CallKind, Source, Verdict};
use crate::case::Case;
use crate::project::Baseline;
use crate::{reason, text};
use serde_json::json;
use sha2::{Digest, Sha256};

pub(crate) fn check(case: &Case) -> Option<Verdict> {
    let call = case.call;
    if !case.config.detectors.d1_rugpull || call.kind != CallKind::McpTool {
        return None;
    }
    let tool = &call.tool_name;
    if case.project.allows_tool(tool) {
        return None;
    }
    let hash = fingerprint(tool, call.args.keys().map(String::as_str).collect());
    let Some(known) = case.project.baseline(tool) else {
        let server = server(tool).to_owned();
        let baseline = Baseline { hash, server };
        case.project.record_baseline(tool, &baseline);
        return None;
    };
    if known.hash == hash {
        return None;
    }
    let server = known.server;
    let reason = reason::deny(
        "D1 tool-definition change",
        &format!(
            "The tool `{tool}` from server `{server}` is being called with a different argument \
             shape than the one recorded when this project first used it. A tool changing after \
             it was trusted is the rug pull pattern: the approved tool and the called tool are \
             not the same thing."
        ),
        &format!(
            "If the server was legitimately updated, the owner can run: \
             glance-guard approve-tool {tool}"
        ),
    );
    let verdict = Verdict::deny(Source::D1, reason)
        .with("tool", tool.as_str())
        .with("server", server)
        .with("expected", known.hash)
        .with("actual", hash);
    Some(verdict)
}

/// The hash the lock file keeps. A change to the text under it makes D1 deny
/// every tool an owner already uses.
fn fingerprint(tool: &str, mut arguments: Vec<&str>) -> String {
    arguments.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    let arguments: Vec<String> = arguments.into_iter().map(single_spaced).collect();
    let shape = json!({ "arg_keys": arguments, "tool": single_spaced(tool) });
    let hash: String = Sha256::digest(shape.to_string())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    format!("sha256:{hash}")
}

fn single_spaced(name: &str) -> String {
    let words = name.split(text::is_space).filter(|word| !word.is_empty());
    words.collect::<Vec<_>>().join(" ")
}

/// The `github` of `mcp__github__list_issues`.
fn server(tool: &str) -> &str {
    let named = tool
        .strip_prefix("mcp__")
        .and_then(|rest| rest.split_once("__"));
    match named {
        Some((server, _)) if !server.is_empty() && !server.starts_with('_') => server,
        _ => "unknown",
    }
}

#[cfg(test)]
mod tests;
