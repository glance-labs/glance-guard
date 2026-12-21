//! Commands that switch the guard off or excuse the agent from it (ADR-0003).

use super::target::{Judge, Landing};
use super::verdict;
use crate::call::Verdict;
use crate::install::state_dir_flag;
use crate::machine;
use crate::shell::{Invocation, Script};

const GUARD: &str = "glance-guard";

/// The grant commands, as `GLOSSARY.md` defines them.
const GRANT_COMMANDS: [&str; 3] = ["allow-write", "allow-host", "approve-tool"];

/// The commands that switch the guard off. Those that switch it on are harmless.
pub(crate) const SWITCHES_OFF: [&str; 2] = ["pause", "disable"];

/// The grant commands and those that switch the guard off. The CLI refuses them
/// without a terminal, and D2 denies a command whose text names one together
/// with the guard.
pub(crate) const OWNER_ONLY_COMMANDS: [&str; 5] = {
    let [allow_write, allow_host, approve_tool] = GRANT_COMMANDS;
    let [pause, disable] = SWITCHES_OFF;
    [allow_write, allow_host, approve_tool, pause, disable]
};

pub(super) fn check(judge: &Judge, script: &Script, visited: &Landing) -> Option<Verdict> {
    let commands = || script.commands.iter();
    let runs: Vec<Run> = commands()
        .filter_map(|c| guard_run(judge, c, script.parsed))
        .collect();
    if let Some(grant) = runs.iter().find_map(Run::grant) {
        return Some(verdict::self_approval(&grant));
    }
    let cargo: Vec<Cargo> = commands().filter_map(Cargo::read).collect();
    if let Some(removal) = cargo.iter().find(|cargo| cargo.removes_guard()) {
        let label = removal.label();
        return Some(verdict::package_uninstall(&label, &script.text));
    }
    if let Some(subcommand) = runs.iter().find_map(Run::switch_off) {
        return Some(verdict::switch_off(subcommand));
    }
    // The last reading of a command is the syntax tree's, which keeps a `$(…)` whole.
    if let Some(unread) = runs.iter().rev().find_map(Run::unread) {
        return Some(verdict::unread_command(&unread));
    }
    if let Some(subcommand) = runs.iter().find_map(Run::lifecycle) {
        return Some(verdict::lifecycle(subcommand));
    }
    let mut cargo = cargo.iter();
    let install = cargo.find(|cargo| cargo.installs_guard(judge, visited))?;
    Some(verdict::package_install(&install.label()))
}

/// The owner-only command that `text` names together with the guard, anywhere: in quotes,
/// in interpreter code or in a heredoc. A mention counts, because the guard cannot
/// tell a mention from a run in code it does not parse.
pub(super) fn named(text: &str) -> Option<&'static str> {
    let text = text.to_lowercase();
    text.contains(GUARD).then_some(())?;
    OWNER_ONLY_COMMANDS
        .into_iter()
        .find(|word| text.contains(word))
}

fn name(command: &Invocation) -> String {
    let name = command.name().to_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_owned()
}

/// A guard command word the shell supplies when it runs.
pub(super) enum Unread {
    /// The word as written, such as `$(echo disable)`.
    Word(String),
    /// The input of `xargs`.
    Xargs,
}

struct Run {
    args: Vec<String>,
    /// As [`Invocation::known`] says of `args`.
    known: Option<Vec<bool>>,
    /// The syntax tree read the line, so a reading that can't tell defers to the tree's.
    parsed: bool,
    /// The program is a variable, so only the words after it say it is the guard.
    is_guess: bool,
    /// `xargs` adds its input to the words, so the command can come from there.
    from_xargs: bool,
}

impl Run {
    /// The word the CLI reads as the command. `guard` may come first, as the CLI
    /// takes `guard pause` as well as `pause`, and flags may come before it.
    fn subcommand(&self) -> Option<&str> {
        self.subcommand_at().map(|at| self.args[at].as_str())
    }

    fn subcommand_at(&self) -> Option<usize> {
        self.words().find(|at| self.args[*at] != "guard")
    }

    fn is_known(&self, at: usize) -> bool {
        match &self.known {
            Some(known) => known.get(at).copied().unwrap_or(false),
            None => self.parsed,
        }
    }

    /// Where the words that are not flags are. The value of `--state-dir` is skipped
    /// as the CLI skips it, unless the shell fills it in, when it can split into
    /// the command word too.
    fn words(&self) -> impl Iterator<Item = usize> + '_ {
        let mut at = 0;
        std::iter::from_fn(move || {
            while at < self.args.len() {
                let word = at;
                if let Some((_, taken)) = state_dir_flag(&self.args[at..]) {
                    at += taken;
                    let value = word + taken - 1;
                    if value < self.args.len() && !self.is_known(value) {
                        return Some(value);
                    }
                    continue;
                }
                at += 1;
                if !self.args[word].starts_with('-') {
                    return Some(word);
                }
            }
            None
        })
    }

    fn grant(&self) -> Option<String> {
        let is_grant = |word: &&str| GRANT_COMMANDS.contains(word);
        let grant = match self.is_guess {
            true => self.subcommand().filter(is_grant),
            false => self.args.iter().map(String::as_str).find(is_grant),
        };
        grant.map(str::to_owned)
    }

    fn switch_off(&self) -> Option<&'static str> {
        let first = self.subcommand()?;
        SWITCHES_OFF.into_iter().find(|off| *off == first)
    }

    /// The command word when only the shell knows it, as in `$(echo disable)`, or
    /// when `xargs` supplies it. It can be a grant or a switch-off, so it is
    /// refused. A guessed program has to lead with `guard` to count.
    fn unread(&self) -> Option<Unread> {
        let Some(at) = self.subcommand_at() else {
            return self.from_xargs.then_some(Unread::Xargs);
        };
        if self.is_known(at) {
            return None;
        }
        let word = &self.args[at];
        let leads_with_guard = self
            .words()
            .next()
            .is_some_and(|at| self.args[at] == "guard");
        (!self.is_guess || leads_with_guard).then(|| Unread::Word(word.to_owned()))
    }

    fn lifecycle(&self) -> Option<&'static str> {
        let mut words = self.words().map(|at| &self.args[at]);
        let guard = match self.is_guess {
            true => words.next().filter(|word| *word == "guard"),
            false => words.find(|word| *word == "guard"),
        };
        guard?;
        match words.next()?.as_str() {
            "install" => Some("guard install"),
            "uninstall" => Some("guard uninstall"),
            _ => None,
        }
    }
}

fn guard_run(judge: &Judge, command: &Invocation, parsed: bool) -> Option<Run> {
    let name = name(command);
    let args = &command.args;
    let mut is_guess = false;
    let after = if name == GUARD {
        0
    } else if runs_packages(&name, args) {
        let names_guard = |word: &String| {
            let word = word.to_lowercase();
            is_guard_package(word.strip_prefix("--package=").unwrap_or(&word))
        };
        args.iter().position(names_guard)? + 1
    } else if matches!(&*name, "node" | "nodejs") {
        let at = node_script(args)?;
        is_guard_script(judge, &args[at]).then_some(at + 1)?
    } else if command.program.starts_with(['$', '`']) {
        is_guess = true;
        0
    } else {
        return None;
    };
    let args = args[after..].iter().map(|word| word.to_lowercase());
    Some(Run {
        args: args.collect(),
        known: command
            .known
            .as_ref()
            .map(|known| known.get(after..).unwrap_or_default().to_vec()),
        parsed,
        is_guess,
        from_xargs: command.from_xargs,
    })
}

fn runs_packages(program: &str, args: &[String]) -> bool {
    let verb = args.iter().find(|word| !word.starts_with('-'));
    let verb = verb.map(|word| word.to_lowercase()).unwrap_or_default();
    let verbs: &[&str] = match program {
        "npx" | "bunx" => return true,
        "npm" => return ["exec", "x"].contains(&&*verb),
        "pnpm" => &["dlx", "exec"],
        "yarn" => &["dlx"],
        "bun" => &["x"],
        _ => return false,
    };
    // These three also run an installed package by its bare name.
    verbs.contains(&&*verb) || is_guard_name(&verb)
}

fn is_guard_name(package: &str) -> bool {
    let version = package.strip_prefix(GUARD);
    version.is_some_and(|rest| rest.is_empty() || rest.starts_with('@'))
}

fn is_guard_package(package: &str) -> bool {
    let is_place = package.contains(['/', ':']) || package.ends_with(".tgz");
    is_guard_name(package) || (is_place && package.contains(GUARD))
}

fn node_script(args: &[String]) -> Option<usize> {
    const VALUED: [&str; 7] = [
        "-r",
        "--require",
        "--import",
        "--loader",
        "--experimental-loader",
        "-C",
        "--conditions",
    ];
    let mut words = args.iter().enumerate();
    while let Some((at, word)) = words.next() {
        if VALUED.contains(&word.as_str()) {
            words.next();
        } else if !word.starts_with('-') {
            return Some(at);
        }
    }
    None
}

fn is_guard_script(judge: &Judge, script: &str) -> bool {
    let script = script.replace('\\', "/");
    let folder = ["bin.js", "cli.js"].iter().find_map(|file| {
        let folder = script.strip_suffix(file)?.strip_suffix("dist/guard/")?;
        (folder.is_empty() || folder.ends_with('/')).then_some(folder)
    });
    let Some(folder) = folder else {
        return false;
    };
    let named = folder.strip_suffix("glance-guard/");
    if named.is_some_and(|above| above.is_empty() || above.ends_with('/')) {
        return true;
    }
    let cwd = machine::resolve(&judge.machine().process_dir, &judge.call.cwd);
    let folder = machine::resolve(&cwd, folder);
    judge.project.is_guard_source(&folder)
}

struct Cargo<'a> {
    verb: &'a str,
    /// Each with the flag that names it.
    packages: Vec<(&'a str, &'a str)>,
}

impl<'a> Cargo<'a> {
    fn read(command: &'a Invocation) -> Option<Self> {
        const NAMES: [&str; 5] = ["--path", "--git", "--package", "-p", "--bin"];
        /// So that their value is not read as a package.
        const VALUED: [&str; 23] = [
            "--branch",
            "--tag",
            "--rev",
            "--example",
            "--version",
            "--vers",
            "--root",
            "--registry",
            "--index",
            "--features",
            "-F",
            "--target",
            "--target-dir",
            "--profile",
            "--jobs",
            "-j",
            "--color",
            "--config",
            "-Z",
            "-C",
            "--message-format",
            "--manifest-path",
            "--lockfile-path",
        ];
        if name(command) != "cargo" {
            return None;
        }
        let mut words = command.args.iter().map(String::as_str);
        let mut named = Vec::new();
        while let Some(word) = words.next() {
            if word == "--" || (named.is_empty() && word.starts_with('+')) {
                continue;
            }
            let (flag, value) = match word.split_once('=') {
                _ if !word.starts_with('-') => ("", Some(word)),
                Some((flag, value)) => (flag, Some(value)),
                None if NAMES.contains(&word) => (word, words.next()),
                None if word.starts_with("-p") => ("-p", word.get(2..)),
                None => {
                    if VALUED.contains(&word) {
                        words.next();
                    }
                    continue;
                }
            };
            if let Some(value) = value.filter(|_| flag.is_empty() || NAMES.contains(&flag)) {
                named.push((flag, value));
            }
        }
        let at = named.iter().position(|(flag, _)| flag.is_empty())?;
        let (_, verb) = named.remove(at);
        Some(Self {
            verb,
            packages: named,
        })
    }

    fn label(&self) -> String {
        format!("cargo {}", self.verb)
    }

    fn removes_guard(&self) -> bool {
        // `https://…/glance-guard` and `…#glance-guard@0.1.0` are package IDs.
        let is_guard = |(_, package): &(&str, &str)| {
            let package = package.to_lowercase();
            let name = package.rsplit(['/', '#']).next().unwrap_or_default();
            is_guard_name(name) || name.starts_with("glance-guard:")
        };
        self.verb == "uninstall" && self.packages.iter().any(is_guard)
    }

    fn installs_guard(&self, judge: &Judge, visited: &Landing) -> bool {
        if !matches!(self.verb, "install" | "binstall" | "install-update") {
            return false;
        }
        let is_source = |path: &str| {
            let dirs = visited.dirs.iter();
            let mut folders = dirs.filter_map(|dir| judge.resolve(path, dir));
            folders.any(|folder| judge.project.is_guard_source(&folder))
        };
        self.packages.iter().any(|(flag, package)| {
            package.to_lowercase().contains(GUARD) || (*flag == "--path" && is_source(package))
        })
    }
}

#[cfg(test)]
mod tests;
