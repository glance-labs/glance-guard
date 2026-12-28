//! D4: a large body on its way to a host this project has not used.
//!
//! It catches what D3 cannot: a source tree or a database dump holds no known
//! secret. Large sends are often wanted, so it asks and never denies.

use crate::call::{CallKind, Source, Verdict};
use crate::case::Case;
use crate::{reason, shell, surface, text};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub(crate) fn check(case: &Case) -> Option<Verdict> {
    if !case.config.detectors.d4_bulk_egress || case.channels().is_empty() {
        return None;
    }
    let bytes = body_size(case);
    if bytes as f64 <= case.config.d4_bulk_egress_kb * 1024.0 {
        return None;
    }
    let hosts = case.hosts();
    let host = hosts.iter().find(|host| !case.project.allows_host(host))?;
    let what = format!("This call sends about {} to {host}.", readable(bytes));
    let why = "That host has not been used by this project before.";
    let remedy = format!(
        "The owner can trust that host by running `glance-guard allow-host {host}` in a terminal."
    );
    let reason = reason::ask("D4 bulk-egress", &what, why, "").remedy(&remedy);
    let verdict = Verdict::ask(Source::D4, reason).with("bytes", bytes);
    Some(verdict.with("destination", host.as_str()))
}

/// The size of the largest thing the call sends. A file is measured and never read.
fn body_size(case: &Case) -> u64 {
    let call = case.call;
    match call.kind {
        CallKind::Shell => {
            let command = call.text("command");
            let scan = shell::scan(&command);
            let files = scan.input_files().iter().filter_map(|file| {
                let path = surface::resolve(case.machine(), file, &call.cwd).ok()?;
                case.project.file_size(&path)
            });
            files.chain([inline_body(&command)]).max().unwrap_or(0)
        }
        CallKind::NetFetch | CallKind::McpTool => {
            let body = ["body", "data", "content"];
            match body.iter().find_map(|name| call.arg(name)) {
                Some(Value::String(body)) => text::length(body) as u64,
                Some(body) => text::length(&text::json(body)) as u64,
                None => 0,
            }
        }
        _ => 0,
    }
}

/// The length of the first quoted `-d '…'` or `--data '…'`.
fn inline_body(command: &str) -> u64 {
    static BODY: LazyLock<Regex> = LazyLock::new(|| {
        text::pattern(r#"(?:-d|--data(?:-raw|-binary)?)\s+(?:"([^"]*)"|'([^']*)')"#)
    });
    let body = BODY.captures(command);
    let body = body.and_then(|found| found.get(1).or(found.get(2)));
    body.map_or(0, |body| text::length(body.as_str()) as u64)
}

/// `1.3MB`, rounded half up.
fn readable(bytes: u64) -> String {
    const KB: u128 = 1 << 10;
    const MB: u128 = 1 << 20;
    let size = u128::from(bytes);
    if size >= MB {
        let tenths = (size * 10 + MB / 2) / MB;
        format!("{}.{}MB", tenths / 10, tenths % 10)
    } else if size >= KB {
        format!("{}KB", (size + KB / 2) / KB)
    } else {
        format!("{size} bytes")
    }
}

#[cfg(test)]
mod tests;
