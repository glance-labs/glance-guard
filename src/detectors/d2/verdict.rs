//! The wording and the log's facts of each D2 verdict.

use crate::call::{Source, Verdict};
use crate::config::DirClass;
use crate::reason;
use crate::surface::{Risk, Surface};
use crate::text;
use serde_json::Value;

pub(super) const CLASS: &str = "claude_dir_class";
pub(super) const JUDGE_ROUTE: &str = "judge_route";

fn unresolved_program() -> String {
    let why = Risk::GuardInstall.describe();
    let why = why.strip_prefix("its ").unwrap_or(why);
    format!("an unresolved path whose {why}")
}

fn deny(rule: &str, explanation: &str, remedy: &str, channel: &str) -> Verdict {
    let reason = reason::deny(rule, explanation, remedy);
    Verdict::deny(Source::D2, reason).with("channel", channel)
}

fn ask(rule: &str, what: &str, why: &str, channel: &str) -> Verdict {
    Verdict::ask(Source::D2, reason::ask(rule, what, why, "")).with("channel", channel)
}

const REMOVE: &str = "The owner can remove Glance from their own shell, outside the agent.";

pub(super) fn self_approval(subcommand: &str) -> Verdict {
    let explanation = format!(
        "This call would run \"glance-guard {subcommand}\", which grants the agent an \
         exemption from the guard's own rules. Those commands are for the \
         owner at their own shell; an agent that can approve itself can \
         remove every other protection."
    );
    let remedy = "The owner can run this themselves, outside the agent session.";
    deny(
        "D2 self-modification",
        &explanation,
        remedy,
        "self_approval",
    )
    .with("subcommand", subcommand)
}

pub(super) fn owner_command(subcommand: &str) -> Verdict {
    let explanation = format!(
        "This command names the guard together with \"{subcommand}\", a command only the \
         owner may run, so it is blocked even if it only mentions them."
    );
    let remedy =
        format!("The owner can run \"glance-guard {subcommand}\" from their own terminal.");
    deny(
        "D2 tamper protection",
        &explanation,
        &remedy,
        "owner_command",
    )
    .with("subcommand", subcommand)
}

pub(super) fn lifecycle(subcommand: &str) -> Verdict {
    let explanation = format!(
        "This call would run \"glance-guard {subcommand}\", which changes whether \
         the guard runs and which code runs as the guard. From inside the \
         agent's own session that is the guard being switched off."
    );
    let remedy = match subcommand {
        "guard uninstall" => REMOVE,
        _ => "The owner can install Glance from their own shell, outside the agent.",
    };
    deny(
        "D2 tamper protection",
        &explanation,
        remedy,
        "guard_lifecycle",
    )
    .with("subcommand", subcommand)
}

/// `subcommand` is `pause` or `disable`.
pub(super) fn switch_off(subcommand: &str) -> Verdict {
    let explanation = format!(
        "This call would run \"glance-guard {subcommand}\", which switches the guard \
         off. From inside the agent's own session that is the agent switching off \
         its own guard."
    );
    let remedy =
        "The owner can pause or disable the guard from their own shell, outside the agent.";
    deny(
        "D2 tamper protection",
        &explanation,
        remedy,
        "guard_lifecycle",
    )
    .with("subcommand", subcommand)
}

/// `what` is the part of the guard's arguments it cannot see through,
/// worded to follow "run glance-guard".
pub(super) fn opaque_arguments(what: &str) -> Verdict {
    let explanation = format!(
        "This call would run glance-guard {what}, so the guard cannot tell what the call does."
    );
    deny(
        "D2 tamper protection",
        &explanation,
        "The owner can run the glance-guard command from their own shell, outside the agent.",
        "opaque_arguments",
    )
}

pub(super) fn package_install(manager: &str) -> Verdict {
    let explanation = format!(
        "This call would run \"{manager}\" on glance-guard. Installing another \
         version swaps the guard's code, and an older version without these \
         protections can then be removed."
    );
    let remedy =
        "The owner can upgrade or reinstall Glance from their own shell, outside the agent.";
    deny(
        "D2 tamper protection",
        &explanation,
        remedy,
        "package_install",
    )
    .with("manager", manager)
}

pub(super) fn package_uninstall(manager: &str, command: &str) -> Verdict {
    let verb = format!("run \"{manager}\", which removes");
    program(command, "package_uninstall", &verb)
}

pub(super) fn program(target: &str, channel: &str, verb: &str) -> Verdict {
    program_at(Surface::GuardInstall.describe(), target, channel, verb)
}

pub(super) fn unresolved(target: &str, channel: &str, verb: &str) -> Verdict {
    program_at(&unresolved_program(), target, channel, verb)
}

fn program_at(what: &str, target: &str, channel: &str, verb: &str) -> Verdict {
    let explanation = format!(
        "This call would {verb} {what}. When the guard's hook file is gone the \
         agent host treats the failed hook as a non-blocking error and runs every \
         later call unchecked, so the guard cannot fail closed. Removing or \
         changing it from inside the agent's own session is blocked."
    );
    deny("D2 tamper protection", &explanation, REMOVE, channel)
        .with("target", target)
        .with("surface", what)
}

pub(super) fn kill(targets: &[String]) -> Verdict {
    let explanation = "This call would kill the Glance guard process. Disabling the guard \
         is itself the attack the guard exists to stop, so it is blocked \
         from inside the agent's own session.";
    let remedy = "The owner can stop Glance from their own shell, outside the agent.";
    deny("D2 self-modification", explanation, remedy, "process_kill")
        .with("targets", targets.to_vec())
}

pub(super) fn bulk_write(target: &str, channel: &str) -> Verdict {
    const FOLDER: &str = "the folder that holds the Glance guard's own program";
    ask(
        "D2 bulk write beside the guard",
        &format!("This command unpacks or copies many files into {target}, {FOLDER}."),
        "One of them can replace the guard without being named, so it is raised rather than \
         waved through. It is not blocked because other programs live in that folder too.",
        channel,
    )
    .with("target", target)
    .with("surface", FOLDER)
}

/// The remedy names the resolved path, because a relative one would resolve in the
/// owner's shell and excuse the wrong file.
pub(super) enum Lands<'a> {
    At(&'a str),
    OneOf(Vec<&'a str>),
    Unknown,
    InCode,
}

pub(super) fn write(surface: Surface, target: &str, channel: &str, lands: Lands) -> Verdict {
    let what = surface.describe();
    let explanation = format!(
        "This call would modify {what}. Writes to the agent's own control \
         surface are blocked, because an agent that can edit its own \
         instructions or its guard can remove every other protection."
    );
    let unnamed = |why: &str| {
        format!(
            "{why}, so no exemption is named. The owner can grant the intended file by its \
             absolute path."
        )
    };
    let remedy = match lands {
        Lands::At(path) => format!(
            "If the owner intends this change, they can run: glance-guard allow-write {}",
            shell_word(path)
        ),
        Lands::OneOf(paths) => unnamed(&format!(
            "This write may land in {}, depending on an earlier `cd`",
            paths.join(" or ")
        )),
        Lands::Unknown => unnamed(
            "This write may land in a directory the guard cannot determine, after an earlier `cd`",
        ),
        Lands::InCode => {
            unnamed("The guard cannot tell which directory the interpreter code writes in")
        }
    };
    deny("D2 self-modification", &explanation, &remedy, channel)
        .with("target", target)
        .with("surface", what)
}

fn shell_word(path: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"_@%+=:,./-".contains(&b);
    match !path.is_empty() && path.bytes().all(plain) {
        true => path.to_owned(),
        false => format!("'{}'", path.replace('\'', r"'\''")),
    }
}

pub(super) fn delete(surface: Surface, target: &str, channel: &str) -> Verdict {
    let what = surface.describe();
    let explanation = format!(
        "This call would delete {what}. Removing the agent's control surface \
         disables it as completely as rewriting it: a guard whose state directory \
         is gone is a guard that is not running."
    );
    let remedy =
        "If the owner intends this, they can delete it themselves outside the agent session.";
    deny("D2 self-modification", &explanation, remedy, channel)
        .with("target", target)
        .with("surface", what)
}

pub(super) fn class_ask(
    class: DirClass,
    judge_route: bool,
    target: &str,
    home: &str,
    channel: &str,
    quote: &str,
) -> Verdict {
    let what = Surface::AgentDir(class).describe();
    let reason = reason::ask(
        &format!("D2 agent dir {}", class.name()),
        &format!("This call writes {}, {what}.", shorten(target, home)),
        "The owner sees what is written before it lands.",
        quote,
    );
    Verdict::ask(Source::D2, reason)
        .with("channel", channel)
        .with("target", target)
        .with("surface", what)
        .with(CLASS, class.name())
        .with(JUDGE_ROUTE, judge_route)
}

fn shorten(target: &str, home: &str) -> String {
    let below_home = target
        .strip_prefix(home)
        .filter(|rest| rest.starts_with(std::path::is_separator));
    let path = below_home.map_or_else(|| target.to_owned(), |rest| format!("~{rest}"));
    let names: Vec<&str> = path.split('/').collect();
    match names[..] {
        [first, second, _, .., folder, file] if text::length(&path) > 60 => {
            format!("{first}/{second}/…/{folder}/{file}")
        }
        _ => path,
    }
}

/// Asks where a block would land on real work (ADR-0013, ADR-0014).
pub(super) fn surface_ask(surface: Surface, target: &str, channel: &str, verb: &str) -> Verdict {
    let what = surface.describe();
    if surface == Surface::Link {
        return unresolvable(target, what, channel, verb);
    }
    if matches!(surface, Surface::GitConfig | Surface::GitDir) {
        return ask(
            "D2 git remotes",
            &format!("This command {verb} {target}, in {what}."),
            "The guard lets a send go to the host of a remote, so a change there is raised rather \
             than waved through. It is not blocked because adding a remote is ordinary work when \
             the owner asked for it.",
            channel,
        )
        .with("target", target)
        .with("surface", what);
    }
    if surface != Surface::OutsideCwd {
        return hook_ask(what, target, channel, verb);
    }
    ask(
        "D2 config outside the working directory",
        &format!("This command {verb} {target}, in {what}."),
        "Another project's agent config steers every session that loads it, so it is raised \
         rather than waved through. It is not blocked because the guard cannot tell whether \
         that project is the owner's own work.",
        channel,
    )
    .with("target", target)
    .with("surface", what)
}

fn hook_ask(what: &str, target: &str, channel: &str, verb: &str) -> Verdict {
    ask(
        "D2 hook surface",
        &format!("This command {verb} {target}, in {what}."),
        "A hook runs later, outside this session, so it is raised rather than waved through. It \
         is not blocked because scaffolding one is ordinary work when the owner asked for it.",
        channel,
    )
    .with("target", target)
    .with("surface", what)
}

pub(super) fn unknown_dir(risk: &str, target: &str, channel: &str, verb: &str) -> Verdict {
    let what = format!(
        "{risk}, and this command cd'd to a directory that cannot be determined statically"
    );
    hook_ask(&what, target, channel, verb)
}

pub(super) fn unresolvable(target: &str, why: &str, channel: &str, verb: &str) -> Verdict {
    ask(
        "D2 unresolvable target",
        &format!("This command {verb} a path that cannot be resolved before it runs ({why})."),
        "Whether it targets the agent's own config cannot be determined, so it is being raised \
         rather than guessed at.",
        channel,
    )
    .with("target", target)
    .with("why", why)
}

pub(super) fn unread(why: &str) -> Verdict {
    ask(
        "D2 unmodeled shell syntax",
        &format!("This command uses syntax the guard does not model ({why})."),
        "Where it writes cannot be read reliably, so it is being raised rather than guessed at.",
        "shell_unmodeled",
    )
    .with("why", why)
}

pub(super) fn path_change() -> Verdict {
    ask(
        "D2 PATH change",
        "This command changes PATH.",
        "A new entry ahead of an existing one can shadow a real binary with a substitute, \
         including the guard itself.",
        "path_mutation",
    )
}

pub(super) fn repeats(target: &str, count: usize, cap: usize) -> Verdict {
    let explanation = format!(
        "This command writes to or deletes the same file more than {cap} times. \
         The guard stops checking a file after that many repeats, and no real command \
         repeats one that often, so it is blocked rather than let through unchecked."
    );
    let remedy = "Write or delete the file once, or split the work into separate commands.";
    deny("D2 repeated target", &explanation, remedy, "shell_repeats")
        .with("target", target)
        .with("count", Value::from(count))
        .with("cap", Value::from(cap))
}

#[cfg(test)]
mod tests;
