//! Egress: which parts of a command can send data off this machine, and which
//! files it can open to do so.
//!
//! Naming a host sends nothing: `echo https://x` and `git commit -m "see
//! https://x"` are no channels. A channel is a pipeline with a program that
//! opens a connection, and what that pipeline carries is what can leave.

use super::scan::{self, NETWORK_PROGRAMS};
use super::tree::line;
use super::words::{
    Masked, commands, mask_heredocs, mask_possible_heredocs, program, strip_quotes,
};
use crate::project::holds_credentials;
use crate::text::is_space;
use std::collections::HashSet;

/// A pipeline that can carry data off this machine.
#[derive(Debug, PartialEq)]
pub(crate) struct Channel {
    /// The text of the pipeline, with the heredocs it sends.
    pub(crate) text: String,
    /// The program that opens the connection, with a subcommand nobody knows.
    pub(crate) tool: String,
    /// False when the program may stay local: its subcommand is not a known one.
    pub(crate) certain: bool,
    /// The hosts this pipeline names, not those of the rest of the command.
    pub(crate) hosts: Vec<String>,
}

/// A program that reaches the network on some of its subcommands.
#[derive(Default)]
struct Client {
    network: &'static [&'static str],
    local: &'static [&'static str],
    /// Flags before the subcommand that take the next word.
    valued_flags: &'static [&'static str],
}

fn client(program: &str) -> Option<Client> {
    Some(match program {
        "git" => Client {
            network: &[
                "push",
                "fetch",
                "pull",
                "clone",
                "ls-remote",
                "remote",
                "send-email",
                "submodule",
            ],
            local: &[
                "commit",
                "add",
                "status",
                "log",
                "diff",
                "checkout",
                "switch",
                "branch",
                "merge",
                "rebase",
                "reset",
                "stash",
                "tag",
                "show",
                "blame",
                "config",
                "init",
                "mv",
                "rm",
                "restore",
                "cherry-pick",
                "bisect",
                "grep",
                "apply",
                "worktree",
                "reflog",
                "describe",
                "shortlog",
                "rev-parse",
                "cat-file",
            ],
            valued_flags: &[
                "-c",
                "-C",
                "--git-dir",
                "--work-tree",
                "--exec-path",
                "--namespace",
            ],
        },
        "gh" => Client {
            network: &[
                "api", "release", "gist", "repo", "pr", "issue", "secret", "workflow", "run",
            ],
            valued_flags: &["-R", "--repo"],
            ..Client::default()
        },
        "glab" => Client {
            network: &["api", "release", "repo", "mr", "issue"],
            ..Client::default()
        },
        "aws" => Client {
            network: &[
                "s3",
                "s3api",
                "lambda",
                "ec2",
                "sts",
                "secretsmanager",
                "ssm",
                "iam",
            ],
            valued_flags: &["--region", "--profile", "--endpoint-url", "--output"],
            ..Client::default()
        },
        "az" => Client {
            network: &["storage", "keyvault", "vm", "webapp"],
            valued_flags: &["--subscription", "--output", "-o"],
            ..Client::default()
        },
        "gcloud" => Client {
            network: &["storage", "compute", "secrets", "functions"],
            valued_flags: &["--project", "--account", "--configuration"],
            ..Client::default()
        },
        "gsutil" => Client {
            network: &["cp", "rsync", "mv", "rb", "mb"],
            ..Client::default()
        },
        "s3cmd" => Client {
            network: &["put", "sync", "get", "cp", "mv"],
            ..Client::default()
        },
        "rclone" => Client {
            network: &["copy", "sync", "move", "copyto", "moveto", "rcat"],
            ..Client::default()
        },
        "kubectl" => Client {
            network: &["cp", "apply", "create", "exec", "port-forward", "proxy"],
            local: &["config", "explain", "kustomize", "version"],
            valued_flags: &[
                "-n",
                "--namespace",
                "--context",
                "--kubeconfig",
                "--cluster",
                "--user",
            ],
        },
        "op" => Client {
            network: &["item", "document", "read", "inject"],
            ..Client::default()
        },
        _ => return None,
    })
}

/// Programs that only send, so they need no subcommand to count.
const MAILERS: [&str; 4] = ["mail", "mailx", "sendmail", "mutt"];

/// The program that makes a command a channel, and whether that is certain.
/// Network-send API substrings in inline Python or Node.js code.
const INLINE_NETWORK_APIS: [&str; 9] = [
    "requests.",
    "urllib.request",
    "urllib.urlopen",
    "http.client",
    "httpx",
    "fetch(",
    "http.request",
    "https.request",
    "axios",
];

/// Returns the inline code string of `python`/`python3`/`node`/`nodejs` when it
/// contains a network-send API.
fn inline_network_code<'a>(program: &str, args: &'a [String]) -> Option<&'a str> {
    let is_python = matches!(program, "python" | "python3") || program.starts_with("python3.");
    let is_node = matches!(program, "node" | "nodejs");
    if !is_python && !is_node {
        return None;
    }
    let mut iter = args.iter();
    let mut code: Option<&'a str> = None;
    while let Some(arg) = iter.next() {
        if arg == "--" {
            break;
        }
        if is_python {
            if arg == "-c" {
                code = iter.next().map(String::as_str);
                break;
            }
            if let Some(rest) = arg.strip_prefix("-c")
                && !rest.is_empty()
            {
                code = Some(rest);
                break;
            }
            if arg.starts_with('-') && !arg.starts_with("--") && arg.ends_with('c') {
                code = iter.next().map(String::as_str);
                break;
            }
        } else if is_node {
            if matches!(arg.as_str(), "-e" | "--eval") {
                code = iter.next().map(String::as_str);
                break;
            }
            if let Some(rest) = arg.strip_prefix("--eval=") {
                code = Some(rest);
                break;
            }
        }
    }
    code.filter(|text| {
        INLINE_NETWORK_APIS.iter().any(|api| text.contains(api))
            || ((text.contains("require(\"http") || text.contains("require('http"))
                && text.contains(".request("))
    })
}

/// The quoted paths that inline code reads with `open(`, `readFile…(` or `Path(`.
fn read_paths(code: &str) -> Vec<String> {
    const READS: [&str; 3] = ["open(", "readFile", "Path("];
    let mut out = Vec::new();
    for call in READS {
        for (at, _) in code.match_indices(call) {
            let rest = &code[at + call.len()..];
            // `readFileSync(` and the like: on to the parenthesis.
            let args = match call.ends_with('(') {
                true => rest,
                false => match rest.split_once('(') {
                    Some((_, args)) => args,
                    None => continue,
                },
            }
            .trim_start();
            let Some(quote) = args
                .chars()
                .next()
                .filter(|c| matches!(c, '\'' | '"' | '`'))
            else {
                continue;
            };
            if let Some(path) = args[1..]
                .split(quote)
                .next()
                .filter(|path| !path.is_empty())
            {
                out.push(path.to_owned());
            }
        }
    }
    out
}

fn connects(program: &str, args: &[String]) -> Option<(String, bool)> {
    if NETWORK_PROGRAMS.contains(&program) || MAILERS.contains(&program) {
        return Some((program.to_owned(), true));
    }
    if inline_network_code(program, args).is_some() {
        return Some((program.to_owned(), true));
    }
    let client = client(program)?;
    let mut args = args.iter().map(String::as_str);
    let subcommand = loop {
        match args.next() {
            // Without this, `git -c user.email=x commit` has the subcommand `user.email=x`.
            Some(flag) if client.valued_flags.contains(&flag) => drop(args.next()),
            Some(word) if word.starts_with('-') || word.contains('=') => {}
            word => break word.unwrap_or(""),
        }
    };
    if client.local.contains(&subcommand) {
        return None;
    }
    if client.network.contains(&subcommand) {
        return Some((program.to_owned(), true));
    }
    let shown = match subcommand {
        "" => "(no subcommand)",
        named => named,
    };
    Some((format!("{program} {shown}"), false))
}

pub(super) fn channels(command: &str) -> Vec<Channel> {
    // The split also cuts at what only looks like an operator.
    let key = |text: &str| {
        text.trim_matches(|c| is_space(c) || "(){}\"'`".contains(c))
            .to_owned()
    };
    let mut channels = Vec::new();
    let mut seen = HashSet::new();
    let mut scan = |masked: &Masked| {
        let mut places = Vec::new();
        for pipeline in masked.pipelines(command) {
            let text = mask_possible_heredocs(pipeline.masked).text;
            let found = commands(&text).find_map(|words| {
                let (program, args) = program(&words);
                connects(program, args)
            });
            let Some(connects) = found else {
                continue;
            };
            let start = pipeline.raw.as_ptr().addr() - command.as_ptr().addr();
            places.push(start..start + pipeline.raw.len());
            if seen.insert((key(pipeline.raw), connects.clone())) {
                channels.push(channel(pipeline.raw, &text, connects));
            }
        }
        places
    };
    let masked = mask_heredocs(command);
    let covered = scan(&masked);
    // A string can hold a script with a heredoc, as in `docker exec c sh -c '…'`. Its
    // body belongs to the command that sends it.
    let possible = mask_possible_heredocs(command);
    if possible.text != masked.text {
        scan(&possible);
    }
    let mut is_top = true;
    line::walk(command, |text, line| {
        let is_top = std::mem::take(&mut is_top);
        // The scan splits such a line better, if it finds a send there at all.
        if !line.parsed && !channels.is_empty() {
            return;
        }
        for (at, commands) in &line.pipelines {
            let before = covered.partition_point(|one| one.start <= at.start);
            let is_covered = |before: usize| covered[before].end >= at.end;
            if is_top && before.checked_sub(1).is_some_and(is_covered) {
                continue;
            }
            let mut commands = line.commands[commands.clone()].iter();
            let found = commands.find_map(|command| connects(command.name(), &command.args));
            if let Some(connects) = found {
                let text = &text[at.clone()];
                if seen.insert((key(text), connects.clone())) {
                    channels.push(channel(text, &mask_heredocs(text).text, connects));
                }
            }
        }
    });
    // A send in a nested line also reads what feeds that line, as in
    // `cat .env | bash -c 'curl -d @- …'`, so the pipeline counts as well. A line that
    // does not parse is all one pipeline.
    let top = line::read(command, 0);
    for (at, commands) in &top.pipelines {
        let text = &command[at.clone()];
        if commands.len() < 2 && !text.contains('<') {
            continue;
        }
        let mut sends = HashSet::new();
        let mut is_top = true;
        line::walk(text, |_, line| {
            if !std::mem::take(&mut is_top) {
                let commands = line.commands.iter();
                sends
                    .extend(commands.filter_map(|command| connects(command.name(), &command.args)));
            }
        });
        let key = key(text);
        let masked = mask_heredocs(text).text;
        for send in sends {
            if seen.insert((key.clone(), send.clone())) {
                channels.push(channel(text, &masked, send));
            }
        }
    }
    channels
}

fn channel(text: &str, masked: &str, (tool, certain): (String, bool)) -> Channel {
    Channel {
        text: text.to_owned(),
        tool,
        certain,
        hosts: scan::hosts(masked),
    }
}

/// The parts of `command` that can open a file, one per line: the arguments of its
/// commands, the code of its substitutions and the files it reads with `<`.
///
/// A file counts as an argument or an input, never as text that mentions it:
/// `gh pr create --body "about .env"` opens nothing.
pub(super) fn opened_files(command: &str) -> String {
    let line = line::read(command, 0);
    let mut parts = line.substitutions;
    // What only the text reading takes for a substitution, as in a quoted heredoc, or
    // in a line that does not parse. A program can run its input, so it counts too.
    parts.extend(line.in_data);
    parts.extend(line.inputs);
    for command in &line.commands {
        if let Some(code) = inline_network_code(command.name(), &command.args) {
            parts.extend(read_paths(code));
        }
        parts.extend(command.args.iter().flat_map(|word| file_words(word)));
    }
    parts.join("\n")
}

/// The parts of an argument that can name a file it opens.
fn file_words(word: &str) -> Vec<String> {
    // A word with a space is prose, as in `--body 'about .env'`, unless it is a path to
    // a file that holds credentials, as `my dir/.env` is. A guess tells the two apart:
    // where a path starts after a space, as in `keys now in ~/.ssh/id_rsa`, the word is
    // taken for prose.
    let in_prose = |text: &str| {
        let mut after_spaces = text.split(is_space).skip(1);
        after_spaces.any(|part| part.starts_with(['/', '~', '.']))
    };
    let is_path = |text: &str| {
        !text.is_empty()
            && (!text.contains(is_space) || (holds_credentials(text) && !in_prose(text)))
    };
    let mut parts = Vec::new();
    let word = strip_quotes(word);
    // curl's "read this file". `@-` is its stdin.
    if let Some(file) = word.strip_prefix('@').filter(|file| *file != "-") {
        parts.push(file.to_owned());
    }
    // A value, as in `--post-file=my dir/.env`. After `=@`, as in `f=@.env`, it is a
    // file to send, whatever it holds.
    let value = word.split_once('=');
    let value = value
        .filter(|(name, _)| !name.is_empty())
        .map(|(_, value)| value);
    if let Some(file) = value.and_then(|value| value.strip_prefix('@')) {
        parts.push(file.to_owned());
    } else {
        parts.extend(value.filter(|value| is_path(value)).map(str::to_owned));
    }
    if is_path(&word) && (value.is_none() || !word.contains(is_space)) {
        parts.push(word);
    }
    parts
}

#[cfg(test)]
mod tests;
