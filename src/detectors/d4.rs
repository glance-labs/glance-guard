//! D4: a large body on its way to a host this project has not used.
//!
//! It catches what D3 cannot: a source tree or a database dump holds no known
//! secret. Large sends are often wanted, so it asks and never denies.

use crate::call::{CallKind, Source, Verdict};
use crate::case::Case;
use crate::outbound::Channel;
use crate::shell::{Place, Sent};
use crate::{reason, shell, text};
use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::rc::Rc;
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
    let command = case.call.text("command");
    let reads = reads(case);
    let mut sends = Vec::new();
    for channel in case.channels() {
        // A host that cannot be read can be any that the call names.
        let is_unread = channel.has_unread_host || channel.hosts.is_empty();
        let own = channel.hosts.iter().find(is_new);
        if let Some(host) = own.or(is_unread.then_some(first_new)) {
            let bytes = body_size(case, channel, &reads);
            sends.push(((bytes, own.is_some()), host));
        }
    }
    // What any send can carry. A line that does not parse hides which one has a body.
    let passes_on = shell::scan(&command).passes_on();
    let is_shared = |place: &Rc<Place>| place.is_in(&passes_on);
    let shared = reads
        .iter()
        .filter(|(place, _)| place.as_ref().is_none_or(is_shared));
    let sizes = shared.map(|(_, size)| *size);
    let largest = sizes.fold(inline_body(&command), u64::max);
    sends.push(((largest, false), first_new));
    // Of two with the same size, one that names its host, and then the first.
    let largest = sends.into_iter().rev().max_by_key(|(size, _)| *size);
    largest.map(|((bytes, _), host)| (bytes, host.clone()))
}

fn body_size(case: &Case, channel: &Channel, reads: &[(Option<Rc<Place>>, u64)]) -> u64 {
    let call = case.call;
    match call.kind {
        CallKind::Shell => {
            // A command in the send names the file, or reads it for the send, as the
            // loop does in `while read x; do curl …; done < file`.
            let is_sent = |place: &Rc<Place>| {
                let around = std::slice::from_ref(&**place);
                let mut sends = channel.places.iter();
                place.is_in(&channel.places) || sends.any(|send| send.is_in(around))
            };
            let reads = reads.iter();
            let sent = reads.filter(|(place, _)| place.as_ref().is_some_and(is_sent));
            let scan = shell::scan(&channel.body);
            let named = scan.input_files().iter();
            let sizes = named.filter_map(|file| file_size(case, file));
            let sizes = sizes.chain(sent.map(|(_, size)| *size));
            sizes.fold(inline_body(&channel.body), u64::max)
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

/// Each command that names a file the call reads with `<` or `@`, and that file's size.
/// The place is `None` for a command that can be anywhere.
fn reads(case: &Case) -> Vec<(Option<Rc<Place>>, u64)> {
    let command = case.call.text("command");
    let scan = shell::scan(&command);
    // Two commands can name one file by different folders, as in `wc < ./big; scp big host:`.
    let name = |file: &str| file.rsplit(['/', '\\']).next().map(str::to_owned);
    let inputs = scan.input_files().iter();
    let sizes = inputs.filter_map(|file| Some((file_size(case, file)?, name(file)?)));
    let mut sizes: Vec<_> = sizes.collect();
    // Of two files with the same name, the largest stays in the map.
    sizes.sort_unstable();
    let sizes: HashMap<_, _> = sizes.into_iter().map(|(size, name)| (name, size)).collect();
    let read = |sent: Sent| {
        let files = sent.files.iter();
        let size = files.filter_map(|file| sizes.get(&name(file)?)).max()?;
        Some((sent.place, *size))
    };
    scan.sent().into_iter().filter_map(read).collect()
}

/// A file is measured and never read.
fn file_size(case: &Case, file: &str) -> Option<u64> {
    let path = case.resolve(file, &case.call.cwd).ok()?;
    case.project.file_size(&path)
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
