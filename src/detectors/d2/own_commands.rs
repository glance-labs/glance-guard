//! Commands that switch the guard off or excuse the agent from it (ADR-0003).

use super::target::{Judge, Landing};
use super::verdict;
use crate::call::Verdict;
use crate::machine;
use crate::shell::{Invocation, Script};

const GUARD: &str = "glance-guard";

/// The grant commands, as `GLOSSARY.md` defines them.
const GRANT_COMMANDS: [&str; 4] = ["allow-write", "allow-host", "allow-package", "approve-tool"];

/// The commands that switch the guard off. Those that switch it on are harmless.
pub(crate) const SWITCHES_OFF: [&str; 2] = ["pause", "disable"];

/// The grant commands and those that switch the guard off. The CLI refuses them
/// without a terminal, and D2 denies a command whose text names one together
/// with the guard.
pub(crate) const OWNER_ONLY_COMMANDS: [&str; 6] = {
    let [allow_write, allow_host, allow_package, approve_tool] = GRANT_COMMANDS;
    let [pause, disable] = SWITCHES_OFF;
    [
        allow_write,
        allow_host,
        allow_package,
        approve_tool,
        pause,
        disable,
    ]
};

pub(super) fn check(judge: &Judge, script: &Script, visited: &Landing) -> Option<Verdict> {
    let commands = || script.commands.iter();
    let runs: Vec<Run> = commands().filter_map(|c| guard_run(judge, c)).collect();
    if let Some(grant) = runs.iter().find_map(|run| run.owner_only(&GRANT_COMMANDS)) {
        return Some(verdict::self_approval(grant));
    }
    let cargo: Vec<Cargo> = commands().filter_map(Cargo::read).collect();
    if let Some(removal) = cargo.iter().find(|cargo| cargo.removes_guard()) {
        let label = removal.label();
        return Some(verdict::package_uninstall(&label, &script.text));
    }
    if let Some(off) = runs.iter().find_map(|run| run.owner_only(&SWITCHES_OFF)) {
        return Some(verdict::switch_off(off));
    }
    if let Some(subcommand) = runs.iter().find_map(Run::lifecycle) {
        return Some(verdict::lifecycle(subcommand));
    }
    if let Some(what) = runs.iter().find_map(|run| run.opaque(script.parsed)) {
        return Some(verdict::opaque_arguments(&what));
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

struct Run {
    args: Vec<String>,
    /// `xargs` adds its input to the words.
    from_xargs: bool,
}

impl Run {
    fn has(&self, word: &str) -> bool {
        self.args.iter().any(|arg| arg == word)
    }

    /// Any argument counts, not only the one the CLI reads as its command, so
    /// that nothing here has to read the arguments as the CLI does.
    fn owner_only(&self, among: &[&'static str]) -> Option<&'static str> {
        among.iter().copied().find(|word| self.has(word))
    }

    /// What keeps the guard from knowing each argument the shell will pass. Such
    /// an argument can become a grant or a switch-off, so the call is refused.
    fn opaque(&self, parsed: bool) -> Option<String> {
        // A word of other characters may be one the shell fills in, splits or
        // matches against file names when it runs.
        let is_plain = |arg: &&String| {
            let plain = |c: char| c.is_ascii_alphanumeric() || "-_./=:@,+%".contains(c);
            arg.chars().all(plain)
        };
        if !parsed {
            Some("on a line that does not parse as bash".to_owned())
        } else if self.from_xargs {
            Some("with arguments that xargs reads from its input".to_owned())
        } else {
            let odd = self.args.iter().find(|arg| !is_plain(arg))?;
            Some(format!("with \"{odd}\", which is not a plain word"))
        }
    }

    fn lifecycle(&self) -> Option<&'static str> {
        self.has("guard").then_some(())?;
        match (self.has("install"), self.has("uninstall")) {
            (_, true) => Some("guard uninstall"),
            (true, _) => Some("guard install"),
            _ => None,
        }
    }
}

fn guard_run(judge: &Judge, command: &Invocation) -> Option<Run> {
    let name = name(command);
    let args = &command.args;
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
        // Only its first word can say that a program held in a variable is the guard.
        let leads = |word: &str| word == "guard" || OWNER_ONLY_COMMANDS.contains(&word);
        leads(&args.first()?.to_lowercase()).then_some(0)?
    } else {
        return None;
    };
    let args = args[after..].iter().map(|word| word.to_lowercase());
    Some(Run {
        args: args.collect(),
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
    let cwd = machine::resolve(&judge.machine().process_dir, &judge.case.call.cwd);
    let folder = machine::resolve(&cwd, folder);
    judge.case.project.is_guard_source(&folder)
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
            folders.any(|folder| judge.case.project.is_guard_source(&folder))
        };
        self.packages.iter().any(|(flag, package)| {
            package.to_lowercase().contains(GUARD) || (*flag == "--path" && is_source(package))
        })
    }
}

#[cfg(test)]
mod tests;
