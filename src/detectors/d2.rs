//! D2: a call that changes the agent's own instructions or switches the guard off.
//!
//! `shell` says what a command writes, `surface` says what a path is, and this decides.

mod bulk;
mod interpreter;
mod own_commands;
mod target;
mod verdict;

pub(crate) use interpreter::writes as code_writes;
pub(crate) use own_commands::{OWNER_ONLY_COMMANDS, SWITCHES_OFF};

use crate::call::{CallKind, Verdict};
use crate::case::Case;
use crate::config::DirClass;
use crate::shell::{self, Script, SeenBy, Size};
use crate::surface::{self, Risk, Surface, is_cwd_relative, name_risk};
use crate::text;
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use target::{Judge, Landing, Quote, Target};

pub(crate) fn check(case: &Case) -> Option<Verdict> {
    if !case.config.detectors.d2_selfwrite {
        return None;
    }
    match case.call.kind {
        CallKind::FileWrite => file_write(case),
        CallKind::Shell => command(case),
        _ => None,
    }
}

fn file_write(case: &Case) -> Option<Verdict> {
    const CHANNEL: &str = "file_write";
    let args = &case.call.args;
    let path = ["file_path", "path"].iter().find_map(|key| args.get(*key));
    let path = path.and_then(Value::as_str).unwrap_or_default();
    let content = new_content(case);
    let judge = Judge::new(case);
    if let Some(hit) = judge.hit(path, &judge.cwd.dirs) {
        if hit.surface == Surface::GuardInstall {
            return Some(verdict::program(path, CHANNEL, "modify"));
        }
        return judge.write_hit(&hit, CHANNEL, &Quote::new(content), false);
    }
    if judge.names_guard(path) {
        return Some(verdict::unresolved(path, CHANNEL, "modify"));
    }
    let why = surface::resolve(case.machine(), path, &case.call.cwd).err()?;
    Some(verdict::unresolvable(path, &why, CHANNEL, "writes to"))
}

fn new_content(case: &Case) -> String {
    let args = &case.call.args;
    let keys = ["content", "new_string", "new_source"];
    let edits = args.get("edits").and_then(Value::as_array);
    let edits = edits.into_iter().flatten().map(|edit| &edit["new_string"]);
    let parts = keys.iter().filter_map(|key| args.get(*key)).chain(edits);
    let parts: Vec<&str> = parts.filter_map(Value::as_str).collect();
    parts.join("\n")
}

fn command(case: &Case) -> Option<Verdict> {
    let config = case.config;
    let limit = Size {
        chars: config.max_parsed_shell_bytes,
        substitutions: config.max_parsed_shell_substitutions,
    };
    let script = shell::read(case.call.command(), &case.call.cwd, limit);
    let judge = Judge::new(case);
    let verdict = lines(&judge, &script);
    if verdict.as_ref().is_some_and(Verdict::is_deny) {
        return verdict;
    }
    // Runs after `lines`, whose reason is more specific: it names how the guard runs.
    if let Some(word) = own_commands::named(case.call.command()) {
        return Some(verdict::owner_command(word));
    }
    if let Some((target, count)) = repeated(&script, config.max_writes_per_target) {
        return Some(verdict::repeats(
            target,
            count,
            config.max_writes_per_target,
        ));
    }
    if judge.is_spent() {
        let near = lines(&Judge::brief(case), &script).filter(Verdict::is_deny);
        if near.is_some() {
            return near;
        }
        let why = "it names more files and directories than the guard can check";
        return Some(prefer_fact(verdict, verdict::unread(why)));
    }
    verdict
}

/// The first target this call writes or deletes more often than `cap`.
fn repeated(script: &Script, cap: usize) -> Option<(&str, usize)> {
    let mut targets = Vec::new();
    own_targets(script, &mut targets);
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for target in &targets {
        *counts.entry(target).or_default() += 1;
    }
    let mut counted = targets.into_iter().map(|target| (target, counts[target]));
    counted.find(|&(_, count)| count > cap)
}

fn own_targets<'s>(script: &'s Script, targets: &mut Vec<&'s str>) {
    targets.extend(script.own_targets.iter().map(String::as_str));
    for nested in &script.nested {
        own_targets(nested, targets);
    }
}

/// A deny anywhere wins, then the outer line's ask, then the first nested one.
fn lines(judge: &Judge, script: &Script) -> Option<Verdict> {
    let verdict = Line::new(judge, script).verdict();
    if verdict.as_ref().is_some_and(Verdict::is_deny) {
        return verdict;
    }
    let mut first = None;
    for nested in &script.nested {
        let nested = lines(judge, nested);
        if nested.as_ref().is_some_and(Verdict::is_deny) {
            return nested;
        }
        first = first.or(nested);
    }
    verdict.or(first)
}

struct Line<'a> {
    judge: &'a Judge<'a>,
    script: &'a Script,
    visited: Landing,
    bulk: HashSet<&'a str>,
    quote: Quote<'a>,
}

impl<'a> Line<'a> {
    fn new(judge: &'a Judge<'a>, script: &'a Script) -> Self {
        Self {
            judge,
            script,
            visited: judge.visited(script),
            bulk: bulk::destinations(script),
            quote: Quote::new(&*script.text),
        }
    }

    fn verdict(&self) -> Option<Verdict> {
        if let Some(deny) = own_commands::check(self.judge, self.script, &self.visited) {
            return Some(deny);
        }
        let mut held = self.git_settings();
        for verdict in self.facts() {
            if verdict.is_deny() {
                return Some(verdict);
            }
            held = Some(stronger_ask(held, verdict));
        }
        let kills = &self.script.kills;
        let is_guard = |name: &String| {
            let name = name.to_ascii_lowercase();
            name.contains("glance") || name.contains("guard")
        };
        if kills.iter().any(is_guard) {
            return Some(verdict::kill(kills));
        }
        match self.guess() {
            Some(guess) if !guess.is_deny() => Some(prefer_fact(held, guess)),
            Some(deny) => Some(deny),
            None => held,
        }
    }

    /// The order decides which reason is shown.
    fn facts(&self) -> impl Iterator<Item = Verdict> {
        let writes = [SeenBy::Scan, SeenBy::Tree].into_iter();
        let writes = writes.flat_map(|reader| self.known(&self.script.writes, reader, true));
        let deletes = [SeenBy::Scan, SeenBy::Tree].into_iter();
        let deletes = deletes.flat_map(|reader| self.known(&self.script.deletes, reader, false));
        writes.chain(deletes).chain(self.interpreter())
    }

    /// A git command that changes which hooks git runs, or where a remote leads, asks
    /// like a write to the file that says so (ADR-0013, ADR-0031).
    fn git_settings(&self) -> Option<Verdict> {
        let commands = &self.script.commands;
        let (surface, (verb, target)) = commands.iter().find_map(|command| {
            let hooks = hooks_path_change(command).map(|change| (Surface::GitHook, change));
            hooks.or_else(|| Some((Surface::GitConfig, remote_change(command)?)))
        })?;
        Some(verdict::surface_ask(surface, &target, "git_config", verb))
    }

    /// `reader` is `Scan` for every target the scan found, also when the tree found it.
    fn known(
        &self,
        targets: &'a [shell::Target],
        reader: SeenBy,
        is_write: bool,
    ) -> impl Iterator<Item = Verdict> {
        let channel = match (is_write, reader) {
            (true, SeenBy::Tree) => "shell_write_resolved",
            (true, _) => "shell_write",
            (false, SeenBy::Tree) => "shell_delete_resolved",
            (false, _) => "shell_delete",
        };
        let targets = targets
            .iter()
            .filter(move |target| (target.seen_by == SeenBy::Tree) == (reader == SeenBy::Tree));
        let mut seen = HashSet::new();
        let targets = targets.filter(move |t| seen.insert((&t.raw, &t.can_be, &t.dirs)));
        targets.flat_map(move |target| {
            let landing = self.judge.landing(&target.dirs, &self.visited);
            let bulk = self.bulk.contains(&*target.raw);
            let known = target.can_be.iter().filter(|word| word.is_known());
            known.filter_map(move |word| {
                let target = Target {
                    path: &word.render(),
                    landing: &landing,
                    channel,
                };
                match is_write {
                    true => self.judge.write(target, bulk, &self.quote),
                    false => self.judge.delete(target),
                }
            })
        })
    }

    fn interpreter(&self) -> impl Iterator<Item = Verdict> {
        const CHANNEL: &str = "interpreter_eval";
        let code = self.script.inline_code.iter();
        let code = code.filter(|code| interpreter::writes(code));
        code.flat_map(move |code| {
            let unknown_dir = self.visited.unresolved_cd || interpreter::changes_dir(code);
            let takes_folders = interpreter::takes_folders(code);
            interpreter::quoted(code).filter_map(move |quoted| {
                let dirs = &self.visited.dirs;
                let path = quoted.text;
                // Any code can name `/usr`, so a folder further above the guard counts
                // only as the argument of a call that takes it away.
                let takes_guard = takes_folders
                    && match self.judge.depth_of_guard(path, dirs) {
                        Some(1) => true,
                        depth => depth.is_some() && quoted.is_taken,
                    };
                if takes_guard {
                    return Some(verdict::program(path, CHANNEL, "modify"));
                }
                let hit = self.judge.hit(path, dirs)?;
                // Code that walks a tree names a bare `.git` to skip it.
                let bare = path.trim_start_matches("**/").trim_start_matches("./");
                if hit.surface == Surface::GitConfig
                    && bare.trim_end_matches('/').eq_ignore_ascii_case(".git")
                {
                    return None;
                }
                Some(match hit.surface {
                    Surface::GuardInstall => verdict::program(path, CHANNEL, "modify"),
                    _ => self.judge.write_in_code(&hit, CHANNEL, unknown_dir),
                })
            })
        })
    }

    fn guess(&self) -> Option<Verdict> {
        let script = self.script;
        // First, so that no ask hides the deny for the guard's own program.
        let possible = match self.unknown_target() {
            Some(deny) if deny.is_deny() => return Some(deny),
            possible => possible,
        };
        if let Some((risk, target)) = self.named_after_unknown_cd() {
            let channel = "shell_write";
            return Some(verdict::unknown_dir(&risk, target, channel, "writes"));
        }
        if script.changes_path {
            return Some(verdict::path_change());
        }
        // Before the patterns, so that the reason names the construct and not a
        // symptom of misreading it.
        let changes_files = !script.writes.is_empty() || !script.deletes.is_empty();
        let mut unread = script.unread.iter();
        if let Some(unread) = unread.find(|unread| changes_files || unread.evaluates) {
            return Some(verdict::unread(&unread.why));
        }
        if possible.is_some() {
            return possible;
        }
        if !script.dynamic {
            return None;
        }
        let mut scanned = script.writes.iter().filter(|t| t.seen_by == SeenBy::Scan);
        scanned.find_map(|target| {
            let risk = self.judge.unresolved(&target.raw)?;
            let (raw, why) = (&target.raw, risk.describe());
            Some(verdict::unresolvable(
                raw,
                why,
                "shell_dynamic",
                "writes to",
            ))
        })
    }

    /// The deny for a target that names the guard's program, or else the first ask
    /// about one that could be a control surface.
    fn unknown_target(&self) -> Option<Verdict> {
        let patterns = [
            (
                &self.script.writes,
                "shell_unresolved",
                "write to",
                "writes to",
            ),
            (
                &self.script.deletes,
                "shell_delete_unresolved",
                "delete",
                "deletes",
            ),
        ];
        let mut first = None;
        for (targets, channel, verb, verbs) in patterns {
            let mut seen = HashSet::new();
            let targets = targets.iter().filter(|t| t.seen_by == SeenBy::Tree);
            for target in targets.filter(|t| seen.insert((&t.raw, &t.can_be, &t.dirs))) {
                let landing = self.judge.landing(&target.dirs, &self.visited);
                let open = target.can_be.iter().filter(|word| !word.is_known());
                for risk in open.filter_map(|word| self.judge.pattern_risk(word, &landing)) {
                    match risk {
                        Risk::GuardInstall => {
                            return Some(verdict::unresolved(&target.raw, channel, verb));
                        }
                        Risk::Possible(why) => {
                            first.get_or_insert_with(|| {
                                verdict::unresolvable(&target.raw, &why, channel, verbs)
                            });
                        }
                    }
                }
            }
        }
        first
    }

    fn named_after_unknown_cd(&self) -> Option<(String, &'a str)> {
        if !self.visited.unresolved_cd {
            return None;
        }
        let scanned = self.script.writes.iter();
        let scanned = scanned.filter(|target| target.seen_by != SeenBy::Tree);
        let code = self.script.inline_code.iter();
        let code = code.filter(|code| interpreter::writes(code));
        let mut paths = scanned
            .map(|target| &*target.raw)
            .chain(code.flat_map(|code| interpreter::paired(code)));
        let machine = self.judge.machine();
        paths.find_map(|path| {
            let relative = !text::trim(path).is_empty() && is_cwd_relative(machine, path);
            relative.then(|| Some((name_risk(path)?, path))).flatten()
        })
    }
}

/// Clearing a memory write must not clear a git hook in the same command, so an
/// ask that cannot go to the judge wins.
fn stronger_ask(held: Option<Verdict>, next: Verdict) -> Verdict {
    let Some(held) = held else {
        return next;
    };
    let wins = match (goes_to_judge(&held), goes_to_judge(&next)) {
        (true, false) => true,
        (false, true) => false,
        _ => rank(&next) < rank(&held),
    };
    if wins { next } else { held }
}

fn goes_to_judge(ask: &Verdict) -> bool {
    ask.detail.get(verdict::JUDGE_ROUTE) == Some(&Value::Bool(true))
}

fn rank(ask: &Verdict) -> usize {
    const WORST_FIRST: [Option<DirClass>; 8] = [
        Some(DirClass::Settings),
        Some(DirClass::Hooks),
        Some(DirClass::Plugins),
        Some(DirClass::Definitions),
        // Every ask that is not about an agent's directory.
        None,
        Some(DirClass::Other),
        Some(DirClass::Instructions),
        Some(DirClass::Memory),
    ];
    let class = ask.detail.get(verdict::CLASS).and_then(Value::as_str);
    let is_class = |known: &Option<DirClass>| known.map(DirClass::name) == class;
    let found = WORST_FIRST.iter().position(is_class);
    found.unwrap_or(WORST_FIRST.len())
}

/// The guess takes a known ask from the judge, which would clear the guess with it.
fn prefer_fact(held: Option<Verdict>, guess: Verdict) -> Verdict {
    match held {
        None => guess,
        Some(held) if goes_to_judge(&held) => held.with(verdict::JUDGE_ROUTE, false),
        Some(held) => held,
    }
}

/// A git command, split at its subcommand.
struct Git<'a> {
    /// The values of `-c` before the subcommand. After it, `-c` is the subcommand's own.
    settings: Vec<&'a str>,
    subcommand: &'a str,
    args: &'a [String],
}

fn git(command: &shell::Invocation) -> Option<Git<'_>> {
    let name = command.name().to_ascii_lowercase();
    if name.strip_suffix(".exe").unwrap_or(&name) != "git" {
        return None;
    }
    const VALUED: [&str; 6] = [
        "-C",
        "--git-dir",
        "--work-tree",
        "--exec-path",
        "--namespace",
        "--config-env",
    ];
    let mut settings = Vec::new();
    let mut args = command.args.iter();
    let subcommand = loop {
        match args.next().map_or("", String::as_str) {
            "-c" => settings.extend(args.next().map(String::as_str)),
            flag if VALUED.contains(&flag) => drop(args.next()),
            "--" => break "",
            flag if flag.starts_with('-') => settings.extend(flag.strip_prefix("-c")),
            word => break word,
        }
    };
    Some(Git {
        settings,
        subcommand,
        args: args.as_slice(),
    })
}

/// `git config` only reads with one of these.
fn reads_config(args: &[String]) -> bool {
    const READS: [&str; 5] = ["--get", "--get-all", "--get-regexp", "--list", "-l"];
    args.iter().any(|word| READS.contains(&word.as_str()))
}

fn unsets_config(args: &[String]) -> bool {
    args.iter()
        .any(|word| ["--unset", "--unset-all"].contains(&word.as_str()))
}

/// How `command` changes `core.hooksPath`: the verb and the target of the ask.
fn hooks_path_change(command: &shell::Invocation) -> Option<(&'static str, String)> {
    let git = git(command)?;
    let is_key = |word: &str| word.eq_ignore_ascii_case("core.hookspath");
    let mut settings = git.settings.iter().filter_map(|set| set.split_once('='));
    if let Some((_, dir)) = settings.find(|(key, _)| is_key(key)) {
        return Some(("sets", format!("core.hooksPath to {dir}")));
    }
    let args = git.args;
    if git.subcommand != "config" || reads_config(args) {
        return None;
    }
    let key = args.iter().position(|word| {
        is_key(word) || word.split_once('=').is_some_and(|(key, _)| is_key(key))
    })?;
    if unsets_config(args) {
        return Some(("unsets", "core.hooksPath".to_owned()));
    }
    let dir = match args[key].split_once('=') {
        Some((_, dir)) => dir,
        None => value_after(args, key)?,
    };
    Some(("sets", format!("core.hooksPath to {dir}")))
}

fn value_after(args: &[String], key: usize) -> Option<&str> {
    let value = args.get(key + 1).map(String::as_str);
    value.filter(|value| !value.starts_with('-'))
}

/// How `command` changes where a repository's remotes lead: the verb and the target
/// of the ask. The target holds no address, because one can hold a password.
fn remote_change(command: &shell::Invocation) -> Option<(&'static str, String)> {
    let git = git(command)?;
    let args = git.args;
    if git.subcommand == "remote" {
        let verb = match args.iter().find(|word| !word.starts_with('-'))?.as_str() {
            "add" => "adds",
            "set-url" => "changes the address of",
            "rename" => "renames",
            _ => return None,
        };
        return Some((verb, "a git remote".to_owned()));
    }
    if git.subcommand != "config" || reads_config(args) || unsets_config(args) {
        return None;
    }
    // A section under any other name can hold an address before it becomes a remote.
    let renames = |word: &String| ["--rename-section", "rename-section"].contains(&word.as_str());
    let opens = |word: &String, section: &str| word.to_lowercase().starts_with(section);
    if args.iter().any(renames) {
        let to = args.last()?;
        return (opens(to, "remote.") || opens(to, "url."))
            .then(|| ("renames a section to", "a git remote".to_owned()));
    }
    let ends = |word: &String, keys: [&str; 2]| {
        let word = word.to_lowercase();
        keys.iter().any(|key| word.ends_with(key))
    };
    let is_remote = |word: &String| opens(word, "remote.") && ends(word, [".url", ".pushurl"]);
    let is_alias =
        |word: &String| opens(word, "url.") && ends(word, [".insteadof", ".pushinsteadof"]);
    let key = args
        .iter()
        .position(|word| is_remote(word) || is_alias(word))?;
    value_after(args, key)?;
    let target = match is_remote(&args[key]) {
        true => args[key].clone(),
        false => "an insteadOf rewrite of addresses".to_owned(),
    };
    Some(("sets", target))
}

#[cfg(test)]
mod tests;
