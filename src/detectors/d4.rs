//! D4: a large body on its way to a host this project has not used.
//!
//! It catches what D3 cannot: a source tree or a database dump holds no known
//! secret. Large sends are often wanted, so it asks and never denies.

use crate::call::{CallKind, Source, Verdict};
use crate::case::Case;
use crate::outbound::{self, Channel};
use crate::{reason, shell, text};
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;

pub(crate) fn check(case: &Case) -> Option<Verdict> {
    if !case.config.detectors.d4_bulk_egress || case.channels().is_empty() {
        return None;
    }
    let (bytes, host) = largest_send(case)?;
    if bytes as f64 <= case.config.d4_bulk_egress_kb * 1024.0 {
        return None;
    }
    let what = format!("This call sends about {} to {host}.", readable(bytes));
    let why = "That host has not been used by this project before.";
    let remedy = format!(
        "The owner can trust that host by running `glance-guard allow-host {host}` in a terminal."
    );
    let reason = reason::ask("D4 bulk-egress", &what, why, "").remedy(&remedy);
    let verdict = Verdict::ask(Source::D4, reason).with("bytes", bytes);
    Some(verdict.with("destination", host.as_str()))
}

/// The size of the largest thing that goes to a new host, and that host.
fn largest_send(case: &Case) -> Option<(u64, String)> {
    let is_new = |host: &&String| !case.project.allows_host(host);
    let all_hosts = case.hosts();
    let first_new = all_hosts.iter().find(is_new)?;
    let inputs = input_sizes(case);
    let mut sends = Vec::new();
    for channel in case.channels() {
        // A host that cannot be read can be any that the call names.
        let is_unread = channel.has_unread_host || channel.hosts.is_empty();
        let own = channel.hosts.iter().find(is_new);
        if let Some(host) = own.or(is_unread.then_some(first_new)) {
            let bytes = body_size(case, channel, &inputs);
            sends.push(((bytes, own.is_some()), host));
        }
    }
    if case.call.kind == CallKind::Shell {
        sends.push(((shared_size(case), false), first_new));
    }
    // Of two with the same size, one that names its host, and then the first.
    let largest = sends.into_iter().rev().max_by_key(|(size, _)| *size);
    largest.map(|((bytes, _), host)| (bytes, host.clone()))
}

fn body_size(case: &Case, channel: &Channel, inputs: &[(String, u64)]) -> u64 {
    let call = case.call;
    match call.kind {
        CallKind::Shell => {
            let files = largest_file(case, shell::scan(&channel.body).input_files());
            // `wc -l < big && scp big host:` sends the file that it also reads here.
            let named = inputs
                .iter()
                .filter(|(name, _)| channel.body.contains(name));
            let named = named.map(|(_, size)| *size).max().unwrap_or(0);
            files.max(named).max(inline_body(&channel.body))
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

/// The name, without its folder, and the size of each file that the command reads.
fn input_sizes(case: &Case) -> Vec<(String, u64)> {
    if case.call.kind != CallKind::Shell {
        return Vec::new();
    }
    let command = case.call.text("command");
    let files = outbound::unique(shell::scan(&command).input_files().iter().cloned());
    let sized = files.iter().filter_map(|file| {
        let size = largest_file(case, std::slice::from_ref(file));
        let name = file.rsplit(['/', '\\']).next()?;
        (size > 0 && !name.is_empty()).then(|| (name.to_owned(), size))
    });
    sized.collect()
}

/// The size of what any send in the command can carry, as the file in
/// `while read x; do curl …; done < file`.
fn shared_size(case: &Case) -> u64 {
    let command = case.call.text("command");
    let scan = shell::scan(&command);
    match scan.shared_files() {
        Some(files) => largest_file(case, &files),
        None => largest_file(case, scan.input_files()).max(inline_body(&command)),
    }
}

/// The size of the largest of `files`. A file is measured and never read.
fn largest_file(case: &Case, files: &[String]) -> u64 {
    let sizes = files.iter().filter_map(|file| {
        let path = case.resolve(file, &case.call.cwd).ok()?;
        case.project.file_size(&path)
    });
    sizes.max().unwrap_or(0)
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
