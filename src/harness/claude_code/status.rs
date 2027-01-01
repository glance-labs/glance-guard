//! Claude Code's lines for `guard status`: whether it will run the hook from one
//! directory, and the settings that stop or change it.

use super::install::{self, EnvValue, MOST_NAMES, NOT_CHECKED, Unreadable};
use crate::harness::{Harness, StatusReport, another_has_managed_hook, why_not};
use crate::install::{Binary, Start, hook_runs, hook_state_dir, reinstall_hint};
use crate::machine::Machine;
use crate::project::Switch;
use std::fmt::Write as _;

/// `None` when Claude Code is not on the machine and has no hook.
pub(crate) fn status(machine: &Machine, cwd: &str, switch: Switch) -> Option<StatusReport> {
    let status = install::status(machine, cwd);
    if status.hook.is_none() && !install::found(machine) {
        return None;
    }
    let runs = hook_runs(machine, &status.hook, Harness::ClaudeCode.title());
    let off = &status.hooks_off;
    let broken = hook_state_dir(status.hook_arguments.clone()).err();
    let hint = reinstall_hint(&status.hook_arguments);
    // Beside another harness's managed hook, a plain install would add one that runs as well.
    let only_this_flag = match another_has_managed_hook(Harness::ClaudeCode, machine) {
        true => " --harness claude-code",
        false => "",
    };
    let running = match (&status.hook, &off.stopped_by) {
        (None, _) => {
            format!(
                "NO. The hook is not installed. Run: glance-guard guard install{only_this_flag}"
            )
        }
        (Some((_, Binary::Missing)), _) => {
            let managed_flag = if status.managed { " --managed" } else { "" };
            format!(
                "NO. The file the hook runs does not exist. \
                 Run: glance-guard guard install{managed_flag}{only_this_flag}"
            )
        }
        (_, Some(by)) => {
            let mut why = format!(
                "NO. Claude Code settings stop the hook in this directory.\n{} is true in {} ({} settings)",
                by.key, by.file.path, by.file.scope
            );
            if let Some(command) = off.start_command {
                let to_start = "To start Claude Code with the guard on, run:";
                let _ = write!(why, "\n{to_start} {command}");
            }
            why
        }
        _ if broken.is_some() => {
            "NO. Claude Code blocks every tool call: see claude-code command.".to_owned()
        }
        _ if switch != Switch::On => format!("NO. The guard is {}.", switch.name()),
        _ => "yes".to_owned(),
    };
    let settings = match status.managed {
        true => format!(
            "{} (managed, so no project can switch it off)",
            status.settings
        ),
        false => status.settings.clone(),
    };
    let hook_works = status.is_running() && broken.is_none();
    let why_not = match &broken {
        // The text has this problem and its fix on a line of their own.
        Some(problem) if status.is_running() => Some(format!(
            "Claude Code blocks every tool call: the hook command has {problem}. \
             Run: {}{only_this_flag}",
            hint.command
        )),
        _ => why_not(&running),
    };
    let mut lines = vec![("claude-code file", settings), ("claude-code runs", runs)];
    if let Some(problem) = &broken {
        let fix = format!(
            "every call will be blocked. Run {}{only_this_flag}, which {}.",
            hint.command, hint.effect
        );
        lines.push(("claude-code command", format!("has {problem}; {fix}")));
    }
    if let Some((start, replace)) = status.replace_with.filter(|_| broken.is_none()) {
        let how = match start {
            Start::Shell => "names a shell, which then starts the guard",
            _ => "has no args, so Claude Code starts it in a shell",
        };
        let warning = format!(
            "{how}. A project's settings can set a variable such as BASH_ENV or SHELLOPTS \
             to stop that shell before the guard runs.\nRun {replace}{only_this_flag} to start the guard without one."
        );
        lines.push(("claude-code command", warning));
    }
    lines.extend([
        ("checked for", cwd.to_owned()),
        ("claude-code running", running),
    ]);
    for switch in &off.no_effect {
        let note = format!(
            "{} is true in {}, but Claude Code applies it only in managed settings, so it has no effect here.",
            switch.key, switch.file.path
        );
        lines.push(("note", note));
    }
    // Paths are shorter where they are under the directory just named.
    for variable in &off.project_env {
        let set = match variable.value {
            EnvValue::Empty => "set to an empty value",
            EnvValue::Set => "set",
        };
        let note = format!(
            "{} is {set} in {}. {}",
            variable.name,
            variable.file.relative_to(cwd),
            variable.effect
        );
        lines.push(("project env", note));
    }
    for (file, count) in &off.unnamed_env {
        let variables = match count {
            1 => "variable",
            _ => "variables",
        };
        let note = format!(
            "{} sets {count} more guard-related {variables}. Status lists up to {MOST_NAMES} per file, and skips names it cannot print safely.",
            file.relative_to(cwd)
        );
        lines.push(("project env", note));
    }
    for (file, why) in &off.unreadable {
        let why = match why {
            Unreadable::NotJson => {
                "is not valid JSON. Claude Code ignores a broken settings file, so it was not checked."
            }
            Unreadable::CannotBeOpened => "could not be read, so it was not checked.",
        };
        lines.push(("note", format!("{} {why}", file.path)));
    }
    lines.push(("not checked", NOT_CHECKED.to_owned()));
    Some(StatusReport {
        lines,
        hook_works,
        why_not,
    })
}
