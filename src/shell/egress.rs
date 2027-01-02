//! Egress: which parts of a command can send data off this machine, and which
//! files it can open to do so.
//!
//! Naming a host sends nothing: `echo https://x` and `git commit -m "see
//! https://x"` are no channels. A channel is a pipeline with a program that
//! opens a connection, and what that pipeline carries is what can leave.

use super::invocation::Invocation;
use super::nested::run_by_find;
use super::scan;
use super::tree::line::{self, Place};
use super::tree::{DECLARERS, READERS, WHOLE_COPIES};
use super::words::{
    Masked, commands, mask_heredocs, mask_possible_heredocs, program, strip_quotes,
};
use crate::project::holds_credentials;
use crate::text::is_space;
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// A pipeline that can carry data off this machine.
#[derive(Debug, PartialEq)]
pub(crate) struct Channel {
    /// Everywhere this text stands in the command.
    pub(crate) places: Vec<Place>,
    /// The text of the pipeline, with the heredocs it sends.
    pub(crate) text: String,
    /// The program that opens the connection, with a subcommand nobody knows.
    pub(crate) tool: String,
    /// False when the program may stay local: its subcommand is not a known one.
    pub(crate) certain: bool,
    /// The hosts this pipeline names, not those of the rest of the command.
    pub(crate) hosts: Vec<String>,
    /// It also connects to a host the text does not show.
    pub(crate) has_unread_host: bool,
    /// Only what a `find` runs sends here, so the words of the `find` are no files.
    pub(crate) by_find: bool,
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

/// [`connects`] for what `find -exec` runs. Apart from it, so that a `find` never takes
/// the place of another send in its pipeline.
fn connects_by_find(command: &Invocation) -> Option<(String, bool)> {
    if command.name() != "find" {
        return None;
    }
    let commands = run_by_find(&command.args).map(Invocation::without_redirects);
    most_certain(commands.filter_map(|run| connects(run.name(), &run.args)))
}

/// The commands that read the files `command` names: itself, or those that a `find` runs
/// to send what it finds. [`searched_folders`] has the folders of such a `find`.
fn readers(command: &Invocation) -> Cow<'_, [Invocation]> {
    if connects_by_find(command).is_none() {
        return std::slice::from_ref(command).into();
    }
    let commands = run_by_find(&command.args).map(Invocation::without_redirects);
    commands.collect::<Vec<_>>().into()
}

/// The program that makes a command a channel, and whether that is certain.
fn connects(program: &str, args: &[String]) -> Option<(String, bool)> {
    if scan::uses_network(program, args) || MAILERS.contains(&program) {
        return Some((program.to_owned(), true));
    }
    // ponytail: code that names a URL may send to it, as in `python3 -c 'urlopen("https://…")'`.
    // A URL in a comment counts too, at the cost of an ask, and one built from pieces
    // does not. Parse the language if either shows up in a real call.
    if scan::code_words(program, args).any(|code| scan::url_hosts(code).next().is_some()) {
        return Some((program.to_owned(), false));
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

/// The first certain channel, else the first one. A script that only names a URL
/// must not hide the `curl` after it.
fn most_certain(found: impl Iterator<Item = (String, bool)>) -> Option<(String, bool)> {
    found.min_by_key(|(_, certain)| !certain)
}

pub(super) fn channels(command: &str) -> Vec<Channel> {
    // The split also cuts at what only looks like an operator.
    let key = |text: &str| {
        text.trim_matches(|c| is_space(c) || "(){}\"'`".contains(c))
            .to_owned()
    };
    let mut channels = Vec::new();
    let mut seen = HashMap::new();
    // `masked` is `text` with its heredocs blanked.
    let mut add = |channels: &mut Vec<Channel>, place, text: &str, masked: &str, connects| {
        let id: (String, (String, bool)) = (key(text), connects);
        let at = *seen.entry(id).or_insert_with_key(|(_, connects)| {
            channels.push(channel(text, masked, connects.clone()));
            channels.len() - 1
        });
        channels[at].places.push(place);
    };
    let mut scan = |masked: &Masked| {
        let mut places = Vec::new();
        for pipeline in masked.pipelines(command) {
            let text = mask_possible_heredocs(pipeline.masked).text;
            let found = most_certain(commands(&text).filter_map(|words| {
                let (program, args) = program(&words);
                connects(program, args)
            }));
            let Some(connects) = found else {
                continue;
            };
            let start = pipeline.raw.as_ptr().addr() - command.as_ptr().addr();
            let at = start..start + pipeline.raw.len();
            places.push((at.clone(), connects.1));
            add(
                &mut channels,
                Place::new(0, at),
                pipeline.raw,
                &text,
                connects,
            );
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
    let mut top_pipelines = Vec::new();
    let mut by_find = Vec::new();
    line::walk(command, |text, line| {
        let is_top = line.number == 0;
        if is_top {
            top_pipelines.clone_from(&line.pipelines);
        }
        // The scan splits such a line better, if it finds a send there at all.
        if !line.parsed && !channels.is_empty() {
            return;
        }
        for (at, commands) in &line.pipelines {
            let commands_here = line.commands[commands.clone()].iter();
            if let Some(connects) = most_certain(commands_here.filter_map(connects_by_find)) {
                let place = Place::new(line.number, at.clone());
                by_find.push((place, text[at.clone()].to_owned(), connects));
            }
            let before = covered.partition_point(|(place, _)| place.start <= at.start);
            let cover = before.checked_sub(1).map(|one| &covered[one]);
            let cover = cover.filter(|(place, _)| is_top && place.end >= at.end);
            if cover.is_some_and(|(_, certain)| *certain) {
                continue;
            }
            let commands = line.commands[commands.clone()].iter();
            let found = most_certain(
                commands.filter_map(|command| connects(command.name(), &command.args)),
            );
            // Under an uncertain send the scan found, only a certain one counts. The scan
            // does not look inside `timeout 5 curl …` or `{ curl …; }`.
            let found = found.filter(|(_, certain)| *certain || cover.is_none());
            if let Some(connects) = found {
                let text = &text[at.clone()];
                let place = Place::new(line.number, at.clone());
                add(
                    &mut channels,
                    place,
                    text,
                    &mask_heredocs(text).text,
                    connects,
                );
            }
        }
    });
    // A send in a nested line also reads what feeds that line, as in
    // `cat .env | bash -c 'curl -d @- …'`, so the pipeline counts as well. A line that
    // does not parse is all one pipeline.
    for (at, commands) in &top_pipelines {
        let text = &command[at.clone()];
        if commands.len() < 2 && !text.contains('<') {
            continue;
        }
        let mut sends = HashSet::new();
        line::walk(text, |_, line| {
            if line.number > 0 {
                let commands = line.commands.iter();
                sends
                    .extend(commands.filter_map(|command| connects(command.name(), &command.args)));
            }
        });
        let masked = mask_heredocs(text).text;
        for send in sends {
            add(
                &mut channels,
                Place::new(0, at.clone()),
                text,
                &masked,
                send,
            );
        }
    }
    // Last, so that a `find` never stands for a send that another program makes too.
    for (place, text, connects) in by_find {
        let masked = mask_heredocs(&text).text;
        let count = channels.len();
        add(&mut channels, place, &text, &masked, connects);
        if let Some(new) = channels.get_mut(count) {
            new.by_find = true;
        }
    }
    channels
}

/// The parts of `command` that can pass on what they read: all of it when it writes a file,
/// defines a function or does not parse, else each pipeline that sets a variable.
pub(super) fn passes_on(command: &str) -> Vec<String> {
    let mut is_all = false;
    let mut parts = Vec::new();
    line::walk(command, |text, line| {
        let is_local = |file: &String| file != "/dev/null" && !is_remote(file);
        is_all |= !line.parsed || line.defines_function || line.targets.iter().any(is_local);
        let sets_variable = |command: &Invocation| {
            let name = command.name();
            name.is_empty() || DECLARERS.contains(&name) || READERS.contains(&name)
        };
        for (at, commands) in &line.pipelines {
            if line.commands[commands.clone()].iter().any(sets_variable) {
                parts.push(text[at.clone()].to_owned());
            }
        }
    });
    if is_all {
        return vec![command.to_owned()];
    }
    parts
}

fn channel(text: &str, masked: &str, (tool, certain): (String, bool)) -> Channel {
    let (destinations, others_connect) = ssh_destinations(text);
    let mut hosts = scan::hosts(masked);
    // In `ssh known cat .env | nc new 443`, the host of `ssh` says nothing about `nc`.
    let has_unread_host = destinations.contains(&None) || (others_connect && hosts.is_empty());
    hosts.extend(destinations.into_iter().flatten());
    Channel {
        places: Vec::new(),
        by_find: false,
        text: text.to_owned(),
        tool,
        certain,
        hosts: scan::unique(hosts),
        has_unread_host,
    }
}

/// The hosts that `ssh`, `sftp`, `scp`, `rsync` and `socat` connect to in `text`, and whether
/// another program connects too. The hosts need no user in front, because
/// `~/.ssh/config` can hold it. `None` when one cannot be read.
fn ssh_destinations(text: &str) -> (Vec<Option<String>>, bool) {
    let mut hosts = Vec::new();
    let mut others_connect = false;
    line::walk(text, |_, line| {
        for command in &line.commands {
            for command in &*readers(command) {
                let (program, args) = (command.name(), &command.args);
                match program {
                    "ssh" | "sftp" | "scp" | "rsync" => hosts.extend(hosts_in_args(program, args)),
                    "socat" => hosts.extend(scan::socat_network_addresses(args).map(socat_host)),
                    _ => others_connect |= connects(program, args).is_some(),
                }
            }
        }
    });
    (hosts, others_connect)
}

/// The host in `host:port,options`. `None` for a port to listen on, and for a proxy, which
/// has a second host behind it.
fn socat_host(address: &str) -> Option<String> {
    let (host, port) = address.split(',').next()?.split_once(':')?;
    ssh_host(host).filter(|_| !port.contains(':'))
}

/// Each host in the arguments of one of those programs, `None` for one that cannot be read.
fn hosts_in_args(program: &str, args: &[String]) -> Vec<Option<String>> {
    // The letters whose value is the next word, as the 22 in `ssh -p 22 host`.
    let valued = match program {
        "ssh" => "BbcDEeFIiJLlmOoPpQRSWw",
        "sftp" => "BbcDFiJloPRSs",
        "scp" => "cDFiJloPSX",
        _ => "efBMT",
    };
    const RSYNC_VALUED: [&str; 18] = [
        "--backup-dir",
        "--bwlimit",
        "--chmod",
        "--chown",
        "--exclude",
        "--exclude-from",
        "--files-from",
        "--filter",
        "--include",
        "--info",
        "--link-dest",
        "--log-file",
        "--partial-dir",
        "--password-file",
        "--port",
        "--rsh",
        "--rsync-path",
        "--timeout",
    ];
    let takes_next = |word: &str| {
        let letters = word.strip_prefix('-').filter(|all| !all.starts_with('-'));
        let first = letters.and_then(|all| Some((all, all.find(|c| valued.contains(c))?)));
        first.is_some_and(|(all, at)| at + 1 == all.len())
    };
    let mut operands = Vec::new();
    let mut args = args.iter();
    while let Some(word) = args.next() {
        if takes_next(word) || RSYNC_VALUED.contains(&word.as_str()) {
            args.next();
        } else if !word.starts_with('-') {
            operands.push(strip_quotes(word));
        }
    }
    match program {
        // What follows the host is a command to run there.
        "ssh" | "sftp" => operands.truncate(1),
        _ => {
            // `$DEST` alone can hold a host and its path. These cannot.
            const LOCAL: [&str; 5] = ["$HOME", "$PWD", "$TMPDIR", "$(pwd", "$(mktemp"];
            let in_name = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let is_local = |path: &str| {
                let mut rest = LOCAL.iter().filter_map(|start| path.strip_prefix(start));
                rest.any(|rest| !rest.starts_with(in_name))
            };
            let is_script = |path: &str| path.starts_with("$(") && path.ends_with(')');
            let is_variable =
                |path: &str| is_script(path) || (path.starts_with('$') && !path.contains('/'));
            let destination = operands.pop_if(|path| is_variable(path) && !is_local(path));
            operands.retain(|path| is_remote(path));
            operands.extend(destination);
        }
    }
    operands.iter().map(|to| ssh_host(to)).collect()
}

/// The host in `user@host:path` or `rsync://user@host:port/path`. `None` for a variable,
/// and for an IPv6 address, which `allow-host` does not take.
fn ssh_host(destination: &str) -> Option<String> {
    let address = destination
        .split_once("://")
        .map_or(destination, |(_, address)| address);
    let address = address.split('/').next()?;
    let host = address.rsplit('@').next()?;
    let in_ipv6 = |c: char| c.is_ascii_hexdigit() || c == ':';
    if host.matches(':').count() > 1 && host.chars().all(in_ipv6) {
        return None;
    }
    let host = host.split(':').next()?;
    let in_host = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    (!host.is_empty() && host.chars().all(in_host)).then(|| host.to_lowercase())
}

/// The parts of `command` that can open a file, one per line: the arguments of its
/// commands, the code of its substitutions and the files it reads with `<`.
///
/// A file counts as an argument or an input, never as text that mentions it:
/// `gh pr create --body "about .env"` opens nothing.
///
/// `by_find`: as in [`Channel`].
pub(super) fn opened_files(command: &str, by_find: bool) -> String {
    let mut copies = WHOLE_COPIES;
    let line = line::read(command, 0, &mut copies);
    let mut parts = line.substitutions;
    // What only the text reading takes for a substitution, as in a quoted heredoc, or
    // in a line that does not parse. A program can run its input, so it counts too.
    // A single word sends nothing, such as `~/.ssh` in Markdown's backticks.
    let in_data = line.in_data.into_iter();
    parts.extend(in_data.filter(|code| code.contains(|c| is_space(c) || c == '<')));
    parts.extend(line.inputs);
    for command in &line.commands {
        let commands = match by_find {
            true => readers(command),
            false => std::slice::from_ref(command).into(),
        };
        for command in &*commands {
            // Code opens what it names, so all of it counts.
            parts.extend(scan::code_words(command.name(), &command.args).cloned());
            let sent = sent_args(command.name(), &command.args);
            parts.extend(sent.flat_map(|word| file_words(word)));
        }
    }
    parts.join("\n")
}

/// The arguments that can name a file `program` sends. This skips the key or config
/// that `ssh` logs in with, what `--exclude` names, and the destination of a copy.
fn sent_args<'a>(program: &str, args: &'a [String]) -> impl Iterator<Item = &'a String> {
    let unsent_flags: &[&str] = match program {
        "ssh" | "scp" | "sftp" => &["-i", "-F", "-o"],
        "rsync" | "tar" => &["--exclude"],
        _ => &[],
    };
    let sent = match program {
        "scp" | "rsync" => args.split_last().map_or(args, |(_, rest)| rest),
        _ => args,
    };
    // `-i` after other flags, as in `ssh -fNi key`.
    let is_login = unsent_flags.contains(&"-i");
    let ends_in_i = move |word: &str| {
        let letters = word.strip_prefix('-').filter(|_| is_login);
        letters.is_some_and(|all| all.ends_with('i') && all.chars().all(char::is_alphabetic))
    };
    let mut is_value = false;
    sent.iter().filter(move |word| {
        let was_value = std::mem::take(&mut is_value);
        // `-i key` has its value in the next word, and `-ikey` in this one.
        is_value = !was_value && (unsent_flags.contains(&word.as_str()) || ends_in_i(word));
        !was_value && !is_value && !unsent_flags.iter().any(|flag| word.starts_with(flag))
    })
}

/// A folder that a command sends with everything in it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SentFolder {
    /// As the command names it. It can also turn out to be a file.
    pub(crate) path: String,
    /// The patterns of `--exclude`.
    pub(crate) excludes: Rc<[String]>,
    /// The patterns that a file's name has to fit one of, if there are any.
    pub(crate) names: Rc<[String]>,
}

/// What one command in the call can send from the disk.
#[derive(Debug, PartialEq)]
pub(crate) struct Sent {
    /// `None` when it can be anywhere in the command.
    pub(crate) place: Option<Rc<Place>>,
    /// Where the command runs, as it spells it: `$PWD` is where the call starts.
    /// `None` when the text does not show it.
    pub(crate) folder: Option<Rc<str>>,
    /// The words that can name a file it reads or sends.
    pub(crate) files: Vec<String>,
    /// What `scp -r`, `rsync -a` and `tar -c` send.
    pub(crate) folders: Vec<SentFolder>,
    /// The words of a `find` that sends. They are no files to its own send.
    pub(crate) in_search: bool,
}

/// What `command` and each command line nested in it can send from the disk.
pub(super) fn sent(command: &str) -> Vec<Sent> {
    let mut all = Vec::new();
    line::walk(command, |_, line| {
        type Folders = Vec<SentFolder>;
        let mut add = |origin: &line::Origin, files: Vec<String>, folders: Folders, in_search| {
            // In a line that parses, the text reading only adds a worse copy.
            let is_known = origin.place.is_some() || !line.parsed;
            if is_known && !(files.is_empty() && folders.is_empty()) {
                all.push(Sent {
                    place: origin.place.clone(),
                    folder: origin.folder.clone(),
                    files,
                    folders,
                    in_search,
                });
            }
        };
        for (at, (command, origin)) in line.placed_commands().enumerate() {
            let values = |word: &str| line.values(at, word);
            let named = |reader: &Invocation| {
                let program = reader.name();
                // Their arguments are a host and what runs there. A key can have its name.
                if matches!(program, "ssh" | "sftp" | "cd" | "pushd") {
                    return Vec::new();
                }
                // In an `aws` command a `*` is mostly a filter, as in `--exclude '*'`.
                let is_file = |word: &String| program != "aws" || !word.contains('*');
                let words = sent_args(program, &reader.args).flat_map(|word| values(word));
                let words = words.filter(is_file);
                words.flat_map(|word| file_words(&word)).collect()
            };
            if connects_by_find(command).is_some() {
                add(origin, named(command), Vec::new(), true);
            }
            let mut files: Vec<String> = readers(command).iter().flat_map(named).collect();
            let folders = match command.name() {
                "find" => searched_folders(&command.args),
                program => copied_folders(program, &command.args),
            };
            let folders = folders.into_iter().flat_map(|folder| {
                let paths = values(&folder.path).into_iter();
                paths.map(move |path| SentFolder {
                    path,
                    ..folder.clone()
                })
            });
            let folders: Vec<SentFolder> = folders.collect();
            // `find ~/.ssh/id_* -exec …` starts at files.
            if command.name() == "find" {
                let paths = folders.iter().filter(|folder| folder.names.is_empty());
                files.extend(paths.map(|folder| folder.path.clone()));
            }
            add(origin, files, folders, false);
        }
        for (input, origin) in line.placed_inputs() {
            add(origin, vec![input.clone()], Vec::new(), false);
        }
    });
    all
}

/// The folders whose files `find` hands to a command that sends them, as in
/// `find ~/.ssh -name 'id_*' -exec curl -T {} … \;`.
fn searched_folders(args: &[String]) -> Vec<SentFolder> {
    let takes_file = |run: &Invocation| {
        let program = run.name();
        let mut sent = sent_args(program, &run.args);
        // `git -C {} pull` sends no file that it names.
        !matches!(program, "ssh" | "sftp" | "git")
            && connects(program, &run.args).is_some()
            // `rsync {} /backup/` stays on this machine.
            && (!matches!(program, "scp" | "rsync") || !hosts_in_args(program, &run.args).is_empty())
            && sent.any(|word| word.contains("{}"))
    };
    let mut commands = run_by_find(args).map(Invocation::without_redirects);
    if !commands.any(|run| takes_file(&run)) {
        return Vec::new();
    }
    let is_option = |word: &&String| matches!(word.as_str(), "-H" | "-L" | "-P" | "-E" | "-X");
    let is_path = |word: &&String| !word.starts_with(['-', '(', '!']);
    let paths = args.iter().skip_while(is_option).take_while(is_path);
    let mut paths: Vec<String> = paths.cloned().collect();
    if paths.is_empty() {
        paths.push(".".to_owned());
    }
    let (mut names, mut excludes) = (Vec::new(), Vec::new());
    let mut is_negated = false;
    let mut in_negated_group = false;
    let mut args = args.iter();
    while let Some(word) = args.next() {
        match word.as_str() {
            "!" | "-not" => {
                is_negated = true;
                continue;
            }
            "(" => in_negated_group |= is_negated,
            ")" => in_negated_group = false,
            "-name" | "-iname" => match is_negated || in_negated_group {
                true => excludes.extend(args.next().cloned()),
                false => names.extend(args.next().cloned()),
            },
            "-path" | "-wholename" | "-ipath" if is_negated || in_negated_group => {
                // `*/.git/*` leaves out the name `.git` anywhere.
                let pattern = args
                    .next()
                    .map(|path| path.strip_prefix("*/").unwrap_or(path));
                excludes.extend(pattern.map(str::to_owned));
            }
            // Nobody can say which files these leave.
            "-path" | "-wholename" | "-ipath" | "-regex" | "-iregex" => return Vec::new(),
            // `find` does not look in a folder with one of the names before it.
            "-prune" => excludes.append(&mut names),
            _ => {}
        }
        is_negated = false;
    }
    let (names, excludes) = (Rc::from(names), Rc::from(excludes));
    let folder = |path| SentFolder {
        path,
        excludes: Rc::clone(&excludes),
        names: Rc::clone(&names),
    };
    paths.into_iter().map(folder).collect()
}

fn copied_folders(program: &str, args: &[String]) -> Vec<SentFolder> {
    // What these leave out stands in a file, so nobody can say what is sent.
    const UNREAD_FILTERS: [&str; 4] = [
        "--exclude-from",
        "--exclude-vcs-ignores",
        "--files-from",
        "--filter",
    ];
    let has_letter = |letters: &[char]| {
        let mut options = args.iter().filter_map(|word| word.strip_prefix('-'));
        options.any(|option| !option.starts_with('-') && option.contains(letters))
    };
    let has_flag = |flags: &[&str]| args.iter().any(|word| flags.contains(&word.as_str()));
    let is_tar = program == "tar";
    let takes_folders = match program {
        "scp" => has_letter(&['r']),
        "rsync" => has_letter(&['a', 'r']) || has_flag(&["--archive", "--recursive"]),
        // `tar czf` needs no dash.
        "tar" => {
            let first = args.first().filter(|word| !word.starts_with('-'));
            has_letter(&['c']) || has_flag(&["--create"]) || first.is_some_and(|w| w.contains('c'))
        }
        _ => false,
    };
    let is_filtered = args.iter().any(|word| {
        let starts = UNREAD_FILTERS.iter().any(|flag| word.starts_with(flag));
        let short: &[&str] = if is_tar { &["-X", "-T"] } else { &["-f"] };
        starts || short.contains(&word.as_str())
    });
    if !takes_folders || is_filtered {
        return Vec::new();
    }
    let mut excludes = Vec::new();
    let mut paths = Vec::new();
    // Where `tar -C` moved to.
    let mut dir = String::new();
    let in_dir = |dir: &str, path: &str| match dir.is_empty() || path.starts_with(['/', '~', '$']) {
        true => path.to_owned(),
        false => format!("{}/{path}", dir.trim_end_matches('/')),
    };
    // The next word is the folder, also in `tar -czC dist .` and `tar czC dist .`.
    let moves = |at: usize, word: &str| {
        let letters = word.strip_prefix('-').or((at == 0).then_some(word));
        let is_group = |letters: &str| letters.chars().all(|c| c.is_ascii_alphabetic());
        word == "--directory"
            || letters.is_some_and(|all| all.ends_with('C') && !all.contains('f') && is_group(all))
    };
    let mut args = args.iter().enumerate();
    while let Some((at, word)) = args.next() {
        if word == "--exclude" {
            excludes.extend(args.next().map(|(_, pattern)| pattern.clone()));
        } else if let Some(pattern) = word.strip_prefix("--exclude=") {
            // Bash makes one flag of each name in `--exclude={.git,.env}`.
            let names = pattern.strip_prefix('{').and_then(|p| p.strip_suffix('}'));
            let names = names.map_or(vec![pattern], |names| names.split(',').collect());
            excludes.extend(names.into_iter().map(strip_quotes));
        } else if is_tar && moves(at, word) {
            dir = in_dir(&dir, args.next().map_or("", |(_, to)| to));
        } else if let Some(to) = word
            .strip_prefix("--directory=")
            .or(word.strip_prefix("-C").filter(|_| is_tar))
        {
            dir = in_dir(&dir, to);
        } else if !word.starts_with('-') {
            paths.push(in_dir(&dir, word));
        }
    }
    if !is_tar {
        // A copy between two local folders sends nothing, and a download ends in one.
        let to = paths.iter().rposition(|path| is_remote(path)).unwrap_or(0);
        paths.truncate(to);
        paths.retain(|path| !is_remote(path));
    }
    let (names, excludes) = (Rc::from([]), Rc::from(excludes));
    let folder = |path| SentFolder {
        path,
        excludes: Rc::clone(&excludes),
        names: Rc::clone(&names),
    };
    paths.into_iter().map(folder).collect()
}

/// `host:path` or `rsync://host/path`. On Windows, `c:` is a drive.
fn is_remote(path: &str) -> bool {
    // The `/` in `$(cat /etc/host):/srv` and `${NEW%/}:/srv` is not the path's.
    if ["):", "`:", "}:"].iter().any(|end| path.contains(end)) {
        return true;
    }
    let host = path.split('/').next().unwrap_or_default();
    // Not `[::1]:/srv`, whose first `:` is in the same place.
    let is_drive = cfg!(windows) && host.starts_with(|c: char| c.is_ascii_alphabetic());
    host.find(':').is_some_and(|at| at > usize::from(is_drive))
}

/// The parts of an argument that can name a file it opens.
fn file_words(word: &str) -> Vec<String> {
    // A word with a space is prose, as in `--body 'about .env'`, unless it is a path to
    // a file that holds credentials, as `my dir/.env` is. A guess tells the two apart:
    // where a path starts after a space, as in `keys now in ~/.ssh/id_rsa`, the word is
    // taken for prose.
    let in_prose = |text: &str| {
        let mut after_spaces = text.split(is_space).skip(1);
        after_spaces.any(|part| part.starts_with(['/', '~', '.', '$']))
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
