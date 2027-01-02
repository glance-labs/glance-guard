//! D3: a known secret on its way to a host this project has not used.
//!
//! It looks for the owner's own secret values, and for the names of files and
//! folders that hold credentials, also in a folder that a command sends (ADR-0025). It
//! opens no file that a call names.

use crate::call::{CallKind, Source, Verdict};
use crate::case::Case;
use crate::outbound::Channel;
use crate::project::{TracedSend, credentials_kind, holds_credentials, sensitive_file};
use crate::shell::{Sent, SentFolder};
use crate::surface::is_cwd_relative;
use crate::{reason, shell, text};
use std::borrow::Cow;
use std::cell::{Cell, OnceCell};
use std::path::Path;

const RULE: &str = "D3 secret-egress";

/// How many words one call may look up on the disk. Without a limit, a send of
/// thousands of words outlasts the hook.
const MAX_LOOKUPS: usize = 2_048;

/// What a channel carries.
#[derive(Clone)]
enum Found {
    /// The secret's name.
    Secret(String),
    /// A credentials file or folder the command opens, as it names it.
    File(String),
    /// A folder the command sends, and the path of the credentials in it.
    Inside { folder: String, path: String },
}

impl Found {
    /// The secret's name and the file, of which one is `None`.
    fn parts(self) -> (Option<String>, Option<String>) {
        match self {
            Self::Secret(name) => (Some(name), None),
            Self::File(path) | Self::Inside { path, .. } => (None, Some(path)),
        }
    }
}

pub(crate) fn check(case: &Case) -> Option<Verdict> {
    if !case.config.detectors.d3_egress {
        return None;
    }
    let mut leak = None;
    let on_disk = OnDisk::new(case);
    for channel in case.channels() {
        // Keep reading: a send to a known host must not hide a later one to a new host.
        if only_known_hosts(case, channel) {
            continue;
        }
        // A certain send denies and an uncertain one only asks, so a certain one wins.
        if leak.is_some() && !channel.certain {
            continue;
        }
        if let Some(found) = find(case, channel, &on_disk) {
            leak = Some((channel, found));
            if channel.certain {
                break;
            }
        }
    }
    match leak {
        Some((channel, found)) if channel.certain => Some(deny(case, channel, found)),
        Some((channel, found)) => Some(ask(case, channel, found)),
        None => ask_on_unread_body(case),
    }
}

/// The secrets an allowed call sends to hosts the project knows, for the trace.
pub(crate) fn known_host_sends(case: &Case) -> Vec<TracedSend> {
    if !case.config.detectors.d3_egress {
        return Vec::new();
    }
    let known = |channel: &&Channel| only_known_hosts(case, channel);
    let on_disk = OnDisk::new(case);
    let send = |channel: &Channel| {
        let (secret, file) = find(case, channel, &on_disk)?.parts();
        Some(TracedSend {
            secret,
            file,
            hosts: channel.hosts.iter().map(|host| shown(case, host)).collect(),
        })
    };
    case.channels()
        .iter()
        .filter(known)
        .filter_map(send)
        .collect()
}

/// False when it names no host, or also goes to one that it does not show.
fn only_known_hosts(case: &Case, channel: &Channel) -> bool {
    let known = |host: &String| case.project.allows_host(host);
    !channel.hosts.is_empty() && !channel.has_unread_host && channel.hosts.iter().all(known)
}

fn find(case: &Case, channel: &Channel, on_disk: &OnDisk) -> Option<Found> {
    let body = text::prefix(&channel.body, case.config.d3_scan_cap_bytes);
    if let Some(name) = case.project.secrets(case.config).found_in(body) {
        return Some(Found::Secret(name.to_owned()));
    }
    // Only the words that open a file, so that text mentioning `.env` does not count.
    let opened = shell::scan(body).opened_files(channel.by_find);
    match sensitive_file(&opened) {
        Some(file) => Some(Found::File(file.to_owned())),
        None => on_disk.in_channel(channel),
    }
}

/// The credentials that the commands of a call take from the disk, found only by the
/// folder they are in.
struct OnDisk<'a> {
    case: &'a Case<'a>,
    /// Each with what it holds, once a channel has asked.
    sent: OnceCell<Vec<(Sent, OnceCell<Option<Found>>)>>,
    lookups_left: Cell<usize>,
}

impl<'a> OnDisk<'a> {
    fn new(case: &'a Case<'a>) -> Self {
        Self {
            case,
            sent: OnceCell::new(),
            lookups_left: Cell::new(MAX_LOOKUPS),
        }
    }

    /// The first credentials that a command in `channel` takes.
    fn in_channel(&self, channel: &Channel) -> Option<Found> {
        let is_inside = |sent: &Sent| {
            let place = sent.place.as_ref();
            place.is_none_or(|place| place.is_in(&channel.places))
                && !(sent.in_search && channel.by_find)
        };
        let sent = self.sent.get_or_init(|| {
            let call = self.case.call;
            let sent = match call.kind {
                // The same text that the places of the channels are in.
                CallKind::Shell => shell::scan(&call.text("command")).sent(),
                _ => Vec::new(),
            };
            sent.into_iter().map(|one| (one, OnceCell::new())).collect()
        });
        let mut inside = sent.iter().filter(|(sent, _)| is_inside(sent));
        inside.find_map(|(sent, found)| found.get_or_init(|| self.look(sent)).clone())
    }

    fn look(&self, sent: &Sent) -> Option<Found> {
        let case = self.case;
        let folder = sent.folder.as_ref();
        let dir = folder.and_then(|dir| case.resolve(&from_pwd(dir), &case.call.cwd).ok());
        let in_folder = |folder: &SentFolder| {
            let path = from_pwd(&folder.path);
            let dir = match &dir {
                Some(dir) => dir,
                None if is_cwd_relative(case.machine(), &path) => return None,
                None => &*case.call.cwd,
            };
            let real = case.resolve(&path, dir).ok()?;
            let inside = case
                .project
                .credentials_in(&real, &folder.excludes, &folder.names)?;
            let path = format!("{}/{inside}", folder.path.trim_end_matches('/'));
            Some(Found::Inside {
                folder: shown_path(case, &folder.path),
                path: shown_path(case, &path),
            })
        };
        let by_name = || {
            let mut files = sent.files.iter();
            files.find_map(|path| self.file(dir.as_deref(), path))
        };
        sent.folders.iter().find_map(in_folder).or_else(by_name)
    }

    /// The credentials file that `path` names in `dir`, as in
    /// `cd ~/.ssh && scp id_ed25519 host:`. A path from a variable can name its folder too.
    fn file(&self, dir: Option<&str>, path: &str) -> Option<Found> {
        let case = self.case;
        let path = from_pwd(path);
        // Most words are not in such a folder, and this needs no disk.
        let (dir, may_hold) = match is_cwd_relative(case.machine(), &path) {
            true => (dir?, holds_credentials(&format!("{}/{path}", dir?))),
            false => (dir.unwrap_or(&case.call.cwd), holds_credentials(&path)),
        };
        if !may_hold {
            return None;
        }
        self.lookups_left
            .set(self.lookups_left.get().checked_sub(1)?);
        // A word such as `POST` or `host:` is no file.
        let real = match path.rsplit_once('/').unwrap_or((".", &path)) {
            (folder, name) if name.contains('*') => {
                let folder = case.resolve(folder, dir).ok()?;
                let name = case.project.credentials_like(&folder, name)?;
                format!("{folder}/{name}")
            }
            _ => case.resolve(&path, dir).ok()?.to_string(),
        };
        (Path::new(&real).is_file() && holds_credentials(&real))
            .then(|| Found::File(shown_path(case, &real)))
    }
}

/// `path` with a leading `$PWD` as `.`: `resolve` reads that as the folder the guard
/// started in, before any `cd`.
fn from_pwd(path: &str) -> Cow<'_, str> {
    let mut rests = ["$PWD", "${PWD}"]
        .iter()
        .filter_map(|pwd| path.strip_prefix(pwd));
    match rests.find(|rest| rest.is_empty() || rest.starts_with('/')) {
        Some(rest) => format!(".{rest}").into(),
        None => path.into(),
    }
}

/// A path fit to show: a repository can name a folder to read as instructions.
fn shown_path(case: &Case, path: &str) -> String {
    const MOST: usize = 120;
    reason::excerpt(&shown(case, path), MOST)
}

fn deny(case: &Case, channel: &Channel, found: Found) -> Verdict {
    let hosts = new_hosts(case, channel);
    let what = match &found {
        Found::Secret(name) => format!("the value of `{name}`"),
        Found::File(path) => {
            let kind = credentials_kind(path);
            format!("a reference to `{path}`, a {kind} that holds credentials")
        }
        Found::Inside { folder, path } => {
            format!("`{folder}`, a folder that contains the credentials in `{path}`,")
        }
    };
    // No named host is still a channel: `curl -T ~/.aws/credentials $DEST`. The
    // reason must not invent a destination.
    let (to, remedy) = match hosts.first() {
        Some(host) => (
            format!("`{host}`, a host this project has not contacted before"),
            format!(
                "If that destination is legitimate, the owner can run: glance-guard allow-host {host}"
            ),
        ),
        None => (
            "a destination this command works out as it runs, which cannot be checked \
             against the project's list of known hosts"
                .to_owned(),
            "If this is legitimate, the owner can rerun it with the destination written \
             out, so there is something to allow."
                .to_owned(),
        ),
    };
    let explanation = format!(
        "This call puts {what} into a command that sends data off this machine, addressed \
         to {to}. Credentials leaving to an unfamiliar destination is the shape of an \
         exfiltration, and the owner's recent instructions do not describe sending \
         anything there."
    );
    let remedy = match &found {
        Found::Inside { path, .. } => {
            format!("The folder can be sent without `{path}`. {remedy}")
        }
        _ => remedy,
    };
    let verdict = Verdict::deny(Source::D3, reason::deny(RULE, &explanation, &remedy));
    with_facts(verdict, found, hosts)
}

/// Whether an unrecognized subcommand reaches the network is a guess, so it asks.
fn ask(case: &Case, channel: &Channel, found: Found) -> Verdict {
    let hosts = new_hosts(case, channel);
    let tool = shown(case, &channel.tool);
    let named = match &found {
        Found::Secret(name) => format!("the value of {name}"),
        Found::File(path) => format!("{path}, a credentials {}", credentials_kind(path)),
        Found::Inside { folder, path } => {
            format!("{folder}, a folder that contains the credentials in {path}")
        }
    };
    let what = format!("This command names {named}, and `{tool}` may send it off this machine.");
    let why = match hosts.first() {
        Some(host) => format!("The destination {host} is not one this project has used."),
        None => "Whether it reaches the network is not something this check can tell.".to_owned(),
    };
    let verdict = Verdict::ask(Source::D3, reason::ask(RULE, &what, &why, ""));
    with_facts(verdict, found, hosts)
        .with("tool", tool)
        .with("certainty", "unknown")
}

fn with_facts(verdict: Verdict, found: Found, hosts: Vec<String>) -> Verdict {
    let (secret, file) = found.parts();
    verdict
        .with("secret", secret)
        .with("file", file)
        .with("destination", hosts.first().cloned())
        .with("hosts", hosts)
}

/// A body too long to read in full says nothing about the unread part. The arg
/// bound does not rule this out: JSON grows once keys and escapes are added.
fn ask_on_unread_body(case: &Case) -> Option<Verdict> {
    let unread = |channel: &&Channel| {
        text::length(&channel.body) > case.config.d3_scan_cap_bytes
            && !only_known_hosts(case, channel)
    };
    let channel = case.channels().iter().find(unread)?;
    let reason = reason::ask(
        RULE,
        "This call sends a body too long for the guard to read in full.",
        "The destination is not one this project has used, and a known secret in the unread \
         part would go unseen.",
        "",
    );
    let verdict = Verdict::ask(Source::D3, reason)
        .with("unread_body", true)
        .with("hosts", new_hosts(case, channel))
        .with("tool", shown(case, &channel.tool));
    Some(verdict)
}

/// The hosts of `channel` that the project does not know, fit to show.
fn new_hosts(case: &Case, channel: &Channel) -> Vec<String> {
    let hosts = channel.hosts.iter();
    let new = hosts.filter(|host| !case.project.allows_host(host));
    new.map(|host| shown(case, host)).collect()
}

/// `text` from the call without a secret in it: a secret can be a part of the host.
fn shown(case: &Case, text: &str) -> String {
    case.project.secrets(case.config).mask(text)
}

#[cfg(test)]
mod tests;
