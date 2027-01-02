//! What a call can send off this machine, and where to.

use crate::call::{Call, CallKind};
use crate::shell::{self, Place};
use crate::text;
use std::collections::HashSet;

/// One thing that can carry data off the machine, and the text it carries.
///
/// The body is not the whole call: D3 asks whether a secret is in a channel, not
/// whether a secret and a host are in the same command.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Channel {
    /// Everywhere it stands in a shell command.
    pub(crate) places: Vec<Place>,
    /// Every host it names. Empty when the destination is worked out as it runs.
    pub(crate) hosts: Vec<String>,
    /// It also goes to a host that the call does not show.
    pub(crate) has_unread_host: bool,
    /// As in [`shell::Channel`].
    pub(crate) by_find: bool,
    pub(crate) body: String,
    /// What made it a channel, for the owner to read.
    pub(crate) tool: String,
    /// False for a program that can use the network, on an unrecognized subcommand.
    pub(crate) certain: bool,
}

/// Each way `call` can send data. A URL in a command that opens no connection is none.
pub(crate) fn channels(call: &Call) -> Vec<Channel> {
    let with_args = |hosts, body| Channel {
        places: Vec::new(),
        hosts,
        has_unread_host: false,
        by_find: false,
        body,
        tool: call.tool_name.clone(),
        certain: true,
    };
    match call.kind {
        CallKind::Shell => {
            let command = call.text("command");
            let channels = shell::scan(&command).channels().into_iter();
            let own = |channel: shell::Channel| Channel {
                places: channel.places,
                hosts: channel.hosts,
                has_unread_host: channel.has_unread_host,
                by_find: channel.by_find,
                body: channel.text,
                tool: channel.tool,
                certain: channel.certain,
            };
            channels.map(own).collect()
        }
        CallKind::NetFetch => {
            let body = text::json_object(&call.args);
            vec![with_args(hosts_in(&call.text("url")), body)]
        }
        CallKind::McpTool => {
            let body = text::json_object(&call.args);
            let hosts = hosts_in(&body);
            if hosts.is_empty() {
                return Vec::new();
            }
            vec![with_args(hosts, body)]
        }
        _ => Vec::new(),
    }
}

fn hosts_in(text: &str) -> Vec<String> {
    const MOST: usize = 10_001;
    unique(shell::url_hosts(text).take(MOST))
}

/// The first of each, in order.
pub(crate) fn unique(items: impl Iterator<Item = String>) -> Vec<String> {
    let mut seen = HashSet::new();
    items.filter(|item| seen.insert(item.clone())).collect()
}

#[cfg(test)]
mod tests;
