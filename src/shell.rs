//! Reads shell commands: what a command runs, writes, deletes and sends.
//!
//! Text in, data out. It opens no file and judges nothing: which paths matter
//! is the detectors' business. Two readers sit behind it (ADR-0005), a scan that
//! ignores quotes on purpose and a syntax tree, and neither shows in a type here.
//! It never fails: what cannot be read is reported in [`Script::unread`].

mod egress;
mod install;
mod invocation;
mod nested;
mod read;
mod scan;
mod tree;
mod words;

pub(crate) use egress::{Channel, SentFolder, Step};
pub(crate) use install::Install;
pub(crate) use invocation::Invocation;
pub(crate) use scan::url_hosts;
pub(crate) use tree::download::Found as RunsDownload;
pub(crate) use words::{tar_destination, unzip_destination};

use crate::text;
use std::cell::OnceCell;
use std::collections::HashSet;
use tree::download;

/// How much shell text there is to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Size {
    /// In UTF-16 units.
    pub(crate) chars: usize,
    /// `$(`, backticks, `<(` and `>(`, whether or not they open anything.
    pub(crate) substitutions: usize,
}

pub(crate) fn size(command: &str) -> Size {
    let bytes = command.as_bytes();
    let opens = |at: usize| match bytes[at] {
        b'`' => true,
        b'$' | b'<' | b'>' => bytes.get(at + 1) == Some(&b'('),
        _ => false,
    };
    let substitutions = (0..bytes.len()).filter(|&at| opens(at)).count();
    Size {
        chars: text::length(command),
        substitutions,
    }
}

/// What a command's text shows about where it sends data and what it installs.
pub(crate) fn scan(command: &str) -> Scan<'_> {
    Scan {
        command,
        shape: OnceCell::new(),
    }
}

/// The words of every command in `text`, in order.
#[cfg(test)]
pub(crate) fn words(text: &str) -> Vec<String> {
    words::commands(&words::mask_heredocs(text).text)
        .flatten()
        .collect()
}

/// Each command in `text`, parsed through the syntax tree with wrappers unwrapped.
pub(crate) fn invocations(text: &str) -> Vec<Invocation> {
    let mut commands = Vec::new();
    tree::line::walk(text, |_, line| {
        commands.extend(line.commands.iter().cloned())
    });
    commands
}

pub(crate) struct Scan<'a> {
    command: &'a str,
    shape: OnceCell<scan::Shape>,
}

impl<'a> Scan<'a> {
    fn shape(&self) -> &scan::Shape {
        self.shape.get_or_init(|| scan::inspect(self.command))
    }

    /// Every host it names, whether or not anything is sent there.
    pub(crate) fn hosts(&self) -> &[String] {
        &self.shape().hosts
    }

    /// The installs, those in a nested command line such as `bash -c '…'` last.
    /// A command over `limit` is not searched for those.
    pub(crate) fn installs(&self, limit: Option<Size>) -> Vec<Install> {
        let mut installs = self.shape().installs.clone();
        if limit.is_some_and(|limit| !tree::Budget::new(limit).spend(self.command)) {
            return installs;
        }
        // The scan ignores quotes, so it has found some of the nested ones.
        let mut found: HashSet<Install> = installs.iter().cloned().collect();
        let parsed = self::installs(self.command).into_iter();
        installs.extend(parsed.filter(|one| found.insert(one.clone())));
        installs
    }

    /// The files it names after `<` or `@`, as written.
    pub(crate) fn input_files(&self) -> &[String] {
        &self.shape().reads
    }

    /// The [`Self::input_files`] that any of `sends`, the text of its channels, can carry.
    /// `None` when the command does not parse, so nobody can say.
    pub(crate) fn shared_files(&self, sends: &[&str]) -> Option<Vec<String>> {
        egress::shared_files(self.command, self.input_files(), sends)
    }

    /// It can run what it downloads, as in `curl … | sh`.
    pub(crate) fn pipes_download_to_shell(&self) -> bool {
        self.shape().pipes_to_shell && self.shape().uses_network_program
    }

    /// The downloads it runs in any way, as in `bash <(curl …)`. `limit` covers
    /// the strings it hands to a shell too. Needs a stack of 16 MB.
    pub(crate) fn runs_download(&self, limit: Size) -> RunsDownload {
        download::find(self.command, self.hosts(), limit)
    }

    /// The pipelines that can send data off this machine.
    pub(crate) fn channels(&self) -> Vec<Channel> {
        egress::channels(self.command)
    }

    /// The parts of the command that can name a file it opens, one per line.
    pub(crate) fn opened_files(&self) -> String {
        egress::opened_files(self.command)
    }

    /// The folders it sends with everything in them.
    pub(crate) fn sent_folders(&self) -> Vec<SentFolder> {
        egress::sent_folders(self.command)
    }

    /// Its `cd`s and the files its commands read or send, for each command line in it.
    pub(crate) fn steps(&self) -> Vec<Vec<Step>> {
        egress::steps(self.command)
    }

    /// The directories its `cd`s name, in order. `None` when the text does not show one.
    pub(crate) fn cds(&self) -> Option<Vec<String>> {
        let cds = scan::cd_targets(self.command);
        (!cds.unresolved).then_some(cds.directories)
    }
}

/// The installs that the syntax tree shows, those in nested command lines too.
fn installs(command: &str) -> Vec<Install> {
    let mut installs = Vec::new();
    tree::line::walk(command, |_, line| {
        for command in &line.commands {
            installs.extend(install::read(
                command.name(),
                &command.args,
                command.from_xargs,
            ));
        }
    });
    installs
}

/// Reads `command`, run from `cwd`, and every command line nested in it.
///
/// `limit` covers them all together. Past it the rest is not read, and says so
/// in [`Script::unread`]. Needs a stack of 16 MB.
pub(crate) fn read(command: &str, cwd: &str, limit: Size) -> Script {
    read::read(command, cwd, limit)
}

/// A command and every command line nested in it, as one tree.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct Script {
    /// The command line as the shell would get it.
    pub(crate) text: String,
    /// Each program it runs.
    pub(crate) commands: Vec<Invocation>,
    /// The syntax tree read it. If not, the commands are the scan's best guess.
    pub(crate) parsed: bool,
    /// The scan's targets first, then the tree's. The same file can be in both.
    pub(crate) writes: Vec<Target>,
    pub(crate) deletes: Vec<Target>,
    /// Targets this line names itself, repeats kept, for the repeat cap (ADR-0008).
    pub(crate) own_targets: Vec<String>,
    pub(crate) cds: Vec<String>,
    /// A `cd` goes somewhere the text does not say.
    pub(crate) cd_unresolved: bool,
    /// Code handed to an interpreter, as in `python -c`.
    pub(crate) inline_code: Vec<String>,
    pub(crate) kills: Vec<String>,
    pub(crate) changes_path: bool,
    /// A substitution, `eval`, `source` or a pipe into a shell: what runs is not
    /// all in the text.
    pub(crate) dynamic: bool,
    /// Why part of the command cannot be trusted to be read.
    pub(crate) unread: Vec<Unread>,
    /// Command lines it hands to a shell: `bash -c`, `eval`, `$(…)`, `echo … | sh`.
    pub(crate) nested: Vec<Script>,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Unread {
    pub(crate) why: String,
    /// It can run code, so it matters even without a visible write.
    pub(crate) evaluates: bool,
}

/// A file the command can write or delete.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Target {
    /// The word as written, quotes removed.
    pub(crate) raw: String,
    /// What the word can become.
    pub(crate) can_be: Vec<Word>,
    /// The directories that can be current when it is opened.
    pub(crate) dirs: Dirs,
    pub(crate) seen_by: SeenBy,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Dirs {
    pub(crate) known: Vec<Word>,
    /// Also where the command started, and anywhere one of [`Script::cds`] goes.
    pub(crate) visited: bool,
}

impl Dirs {
    /// No reader could place the target.
    fn visited() -> Self {
        Self {
            known: Vec::new(),
            visited: true,
        }
    }
}

/// Which reader found a target. D2 words its log by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SeenBy {
    /// The scan, and the tree has no target of that name.
    Scan,
    Tree,
    /// The scan, and the tree has a target of that name too.
    Both,
}

/// A word whose value may be partly unknown.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) struct Word(pub(crate) Vec<Part>);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Part {
    Literal(String),
    /// `splits`: unquoted, so word splitting can make several names of it.
    Unknown {
        splits: bool,
    },
    Glob(String),
}

impl Word {
    /// Every part is known, so it names one path.
    pub(crate) fn is_known(&self) -> bool {
        let known = |part: &Part| matches!(part, Part::Literal(_));
        self.0.iter().all(known)
    }

    /// The word as text, with a stand-in for each unknown part. The stand-in
    /// holds a `$`, so the text still reads as unresolved.
    pub(crate) fn render(&self) -> String {
        let text = |part: &Part| match part {
            Part::Literal(text) | Part::Glob(text) => text.clone(),
            Part::Unknown { .. } => "$__glance_unresolved__".to_owned(),
        };
        self.0.iter().map(text).collect()
    }

    /// Word splitting can turn it into several file names.
    pub(crate) fn can_split(&self) -> bool {
        let splits = |part: &Part| matches!(part, Part::Unknown { splits: true });
        self.0.iter().any(splits)
    }
}

#[cfg(test)]
mod tests;
