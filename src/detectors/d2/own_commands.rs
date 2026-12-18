//! Commands that switch the guard off or excuse the agent from it (ADR-0003).

use super::target::{Judge, Landing};
use super::{bypass, verdict};
use crate::call::Verdict;
use crate::machine;
use crate::shell::{Invocation, Script};

const GUARD: &str = "glance-guard";

/// `glance` and `glance-scanner` are older names that can still be on a `PATH`.
const PROGRAMS: [&str; 3] = [GUARD, "glance", "glance-scanner"];

const GRANTS: [&str; 3] = ["allow-write", "allow-host", "approve-tool"];

pub(super) fn check(judge: &Judge, script: &Script, visited: &Landing) -> Option<Verdict> {
    let commands = || script.commands.iter();
    let runs: Vec<Run> = commands()
        .filter_map(|c| guard_run(judge, c, visited, &script.text))
        .collect();
    if let Some(grant) = runs.iter().find_map(Run::grant) {
        return Some(verdict::self_approval(&grant));
    }
    let cargo: Vec<Cargo> = commands().filter_map(Cargo::read).collect();
    if let Some(removal) = cargo.iter().find(|cargo| cargo.removes_guard()) {
        let label = removal.label();
        return Some(verdict::package_uninstall(&label, &script.text));
    }
    if let Some(subcommand) = runs.iter().find_map(Run::lifecycle) {
        return Some(verdict::lifecycle(subcommand));
    }
    if bypass::set_by(script) {
        return Some(verdict::bypass("bypass", &script.text));
    }
    let mut cargo = cargo.iter();
    let install = cargo.find(|cargo| cargo.installs_guard(judge, visited))?;
    Some(verdict::package_install(&install.label()))
}

fn name(command: &Invocation) -> String {
    let name = command.name().to_lowercase();
    name.strip_suffix(".exe").unwrap_or(&name).to_owned()
}

struct Run {
    args: Vec<String>,
    /// The program is a variable, so only the words after it say it is the guard.
    is_guess: bool,
}

impl Run {
    fn grant(&self) -> Option<String> {
        let among = if self.is_guess { 1 } else { self.args.len() };
        let mut words = self.args.iter().take(among);
        words.find(|word| GRANTS.contains(&word.as_str())).cloned()
    }

    fn lifecycle(&self) -> Option<&'static str> {
        let mut words = self.args.iter().filter(|word| !word.starts_with('-'));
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

fn guard_run(judge: &Judge, command: &Invocation, visited: &Landing, text: &str) -> Option<Run> {
    let name = name(command);
    let args = &command.args;
    let mut is_guess = false;
    let after = if PROGRAMS.contains(&&*name) {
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
    } else if name == "cargo" {
        cargo_run_args_start(judge, args, visited)?
    } else if command.program.starts_with(['$', '`']) {
        is_guess = true;
        0
    } else {
        return None;
    };
    let args = args[after..]
        .iter()
        .flat_map(|word| expand_braces(&word.to_lowercase(), text))
        .collect();
    Some(Run { args, is_guess })
}

/// Expands a simple comma brace token, such as a grant name and a host in braces or
/// a prefix before braces, into its words. Only an unquoted brace expands: quotes
/// and backslashes are gone from the words.
fn expand_braces(word: &str, text: &str) -> Vec<String> {
    let Some(open) = word.find('{') else {
        return vec![word.to_owned()];
    };
    let rest = &word[open + 1..];
    let Some(rel_close) = rest.find('}') else {
        return vec![word.to_owned()];
    };
    let inside = &rest[..rel_close];
    if !inside.contains(',') || inside.contains('{') || !unquoted_brace(word, text) {
        return vec![word.to_owned()];
    }
    let prefix = &word[..open];
    let suffix = &rest[rel_close + 1..];
    inside
        .split(',')
        .take(64)
        .map(|part| format!("{prefix}{part}{suffix}"))
        .collect()
}

/// Whether the lowercased word is written in the text with its braces outside
/// quotes and not escaped, in any place it stands.
fn unquoted_brace(word: &str, text: &str) -> bool {
    let lower = text.to_lowercase();
    let bytes = lower.as_bytes();
    let open = word.find('{').unwrap_or(0);
    let close = word[open..]
        .find('}')
        .map_or(word.len(), |at| open + at + 1);
    let (prefix, braces, suffix) = (&word[..open], &word[open..close], &word[close..]);
    let mut single = false;
    let mut double = false;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if byte == b'\\' && !single {
            i += 2;
            continue;
        }
        if byte == b'\'' && !double {
            single = !single;
        } else if byte == b'"' && !single {
            double = !double;
        } else if byte == b'{'
            && !single
            && !double
            && lower[i..].starts_with(braces)
            && lower[..i].ends_with(prefix)
            && lower[i + braces.len()..].starts_with(suffix)
        {
            return true;
        }
        i += 1;
    }
    false
}

/// When `cargo run` targets the guard source tree, returns the index in `args`
/// where the binary's own arguments begin.
fn cargo_run_args_start(judge: &Judge, args: &[String], visited: &Landing) -> Option<usize> {
    let mut dir_override: Option<String> = None;
    let mut run_at: Option<usize> = None;
    let mut i = 0;
    while i < args.len() {
        let word = args[i].as_str();
        if word == "--" {
            break;
        }
        if run_at.is_none() {
            if word.starts_with('+') {
                i += 1;
                continue;
            }
            if word == "-C" {
                if let Some(dir) = args.get(i + 1) {
                    dir_override = Some(dir.clone());
                }
                i += 2;
                continue;
            }
            if word.starts_with('-') {
                i += 1;
                continue;
            }
            if matches!(word, "run" | "r") {
                run_at = Some(i);
                i += 1;
                continue;
            }
            return None;
        }
        if word == "--manifest-path" {
            if let Some(path) = args.get(i + 1) {
                dir_override = Some(manifest_dir(path));
            }
            i += 2;
            continue;
        }
        if let Some(path) = word.strip_prefix("--manifest-path=") {
            dir_override = Some(manifest_dir(path));
        }
        if matches!(word, "--example" | "--test" | "--bench")
            || word.starts_with("--example=")
            || word.starts_with("--test=")
            || word.starts_with("--bench=")
        {
            return None;
        }
        i += 1;
    }
    let run_at = run_at?;
    let target = dir_override.as_deref().unwrap_or(".");
    let is_source = visited
        .dirs
        .iter()
        .filter_map(|dir| judge.resolve(target, dir))
        .any(|folder| judge.project.is_guard_source(&folder));
    if !is_source {
        return None;
    }
    let after = args[run_at + 1..]
        .iter()
        .position(|w| w == "--")
        .map_or(run_at + 1, |pos| run_at + 1 + pos + 1);
    Some(after)
}

fn manifest_dir(path: &str) -> String {
    let path = path.replace('\\', "/");
    match path.rsplit_once('/') {
        Some(("", _)) => "/".to_owned(),
        Some((dir, _)) => dir.to_owned(),
        None => ".".to_owned(),
    }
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
