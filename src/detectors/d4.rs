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
    let inputs = inputs(case, &command);
    // Each reads the whole command again, which a long one has little time for.
    let (reads, passes_on) = match inputs.is_empty() {
        true => Default::default(),
        false => (reads(&command, &inputs), shell::scan(&command).passes_on()),
    };
    let mut sends = Vec::new();
    for channel in case.channels() {
        // A host that cannot be read can be any that the call names.
        let is_unread = channel.has_unread_host || channel.hosts.is_empty();
        let own = channel.hosts.iter().find(is_new);
        if let Some(host) = own.or(is_unread.then_some(first_new)) {
            let bytes = body_size(case, channel, &inputs, &reads);
            sends.push(((bytes, own.is_some()), host));
        }
    }
    // What any send can carry. A line that does not parse hides which one has a body.
    let sizes = passes_on.iter().map(|part| largest_named(&inputs, part));
    let largest = sizes.fold(inline_body(&command), u64::max);
    sends.push(((largest, false), first_new));
    // Of two with the same size, one that names its host, and then the first.
    let largest = sends.into_iter().rev().max_by_key(|(size, _)| *size);
    largest.map(|((bytes, _), host)| (bytes, host.clone()))
}

fn body_size(case: &Case, channel: &Channel, inputs: &Inputs, reads: &[(Rc<Place>, u64)]) -> u64 {
    let call = case.call;
    match call.kind {
        CallKind::Shell => {
            // The text of a send does not name what a loop around it reads, or `$F`.
            let is_sent = |place: &Rc<Place>| {
                let around = std::slice::from_ref(&**place);
                let mut sends = channel.places.iter();
                place.is_in(&channel.places) || sends.any(|send| send.is_in(around))
            };
            let sent = reads.iter().filter(|(place, _)| is_sent(place));
            let named = largest_named(inputs, &channel.body);
            let sizes = sent.map(|(_, size)| *size);
            sizes.fold(named.max(inline_body(&channel.body)), u64::max)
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

/// The name, without its folder, and the size of each file that a command reads with `<`
/// or `@`. Two commands can write its folder in two ways, as in `wc < ./big; scp big host:`.
type Inputs = HashMap<String, u64>;

fn inputs(case: &Case, command: &str) -> Inputs {
    // The scan skips heredocs, and a send can be in one.
    let sends = case.channels().iter().map(|channel| &*channel.body);
    let mut inputs = Inputs::new();
    if case.call.kind != CallKind::Shell {
        return inputs;
    }
    for text in sends.filter(|text| *text != command).chain([command]) {
        for file in shell::scan(text).input_files() {
            // A file is measured and never read.
            let path = case.resolve(file, &case.call.cwd).ok();
            if let Some(size) = path.and_then(|path| case.project.file_size(&path)) {
                let largest = inputs.entry(file_name(file)).or_default();
                *largest = size.max(*largest);
            }
        }
    }
    inputs
}

fn file_name(path: &str) -> String {
    let name = path.rsplit(['/', '\\']).next();
    name.unwrap_or(path).to_owned()
}

/// The size of the largest of `inputs` that `text` names.
fn largest_named(inputs: &Inputs, text: &str) -> u64 {
    let named = inputs.iter().filter(|(name, _)| text.contains(&**name));
    named.map(|(_, size)| *size).max().unwrap_or(0)
}

/// Where a command names one of `inputs`, and the size of that file.
fn reads(command: &str, inputs: &Inputs) -> Vec<(Rc<Place>, u64)> {
    let read = |sent: Sent| {
        let files = sent.files.iter();
        let size = files
            .filter_map(|file| inputs.get(&file_name(file)))
            .max()?;
        Some((sent.place?, *size))
    };
    let sent = shell::scan(command).sent();
    sent.into_iter().filter_map(read).collect()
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
