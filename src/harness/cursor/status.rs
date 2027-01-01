//! Cursor's lines for `guard status`: whether it will run the hook, and how to fix it.

use super::install::{self, Status};
use crate::harness::{Harness, StatusReport, another_is_managed};
use crate::install::{Binary, hook_runs, hook_state_dir, reinstall_hint};
use crate::machine::Machine;
use crate::project::Switch;

/// `None` when Cursor is not on the machine.
pub(crate) fn status(machine: &Machine, switch: Switch) -> Option<StatusReport> {
    let cursor = install::status(machine)?;
    let another_is_managed = another_is_managed(Harness::Cursor, machine);
    Some(report(machine, &cursor, switch, another_is_managed))
}

/// `another_is_managed` says that another harness's hook is a managed one.
fn report(
    machine: &Machine,
    cursor: &Status,
    switch: Switch,
    another_is_managed: bool,
) -> StatusReport {
    // A new hook goes where another harness's is, and a broken one is replaced where it is.
    let suggest_managed = cursor.managed || (cursor.hook.is_none() && another_is_managed);
    let install_command = match suggest_managed {
        true => "glance-guard guard install --managed".to_owned(),
        false => reinstall_hint(&cursor.arguments).command,
    };
    // Cursor alone: a plain install would also write another harness's user hook, beside
    // a managed one or with Cursor's state folder.
    let install_command = format!("{install_command} --harness cursor");
    let run_install = format!("Run: {install_command}");
    let broken = hook_state_dir(cursor.arguments.clone()).err();
    let running = match &cursor.hook {
        None if cursor.unreadable => {
            format!(
                "NO. {} cannot be read. Fix it, then run: {install_command}",
                cursor.file
            )
        }
        None => format!("NO. The hook is not in {}. {run_install}", cursor.file),
        Some((_, Binary::Missing)) => {
            format!("NO. The file the hook runs does not exist. {run_install}")
        }
        _ if !cursor.missing.is_empty() => format!(
            "NO. {} has no guard hook for {}. {run_install}",
            cursor.file,
            cursor.missing.join(", ")
        ),
        _ if let Some(problem) = &broken => {
            format!(
                "NO. Cursor blocks every tool call: the hook command has {problem}. {run_install}"
            )
        }
        _ if switch != Switch::On => format!("NO. The guard is {}.", switch.name()),
        _ => "yes".to_owned(),
    };
    let file_line = match cursor.managed {
        true => format!("{} (managed, for every user of this machine)", cursor.file),
        false => cursor.file.clone(),
    };
    let mut lines = vec![
        ("cursor file", file_line),
        (
            "cursor runs",
            hook_runs(machine, &cursor.hook, Harness::Cursor.title()),
        ),
        ("cursor running", running),
    ];
    if let Some(user_file) = &cursor.duplicate_in {
        let note = format!(
            "{user_file} has the guard's hook too, so Cursor runs the guard twice on a call.\n\
             Run: glance-guard guard uninstall --harness cursor"
        );
        lines.push(("note", note));
    }
    StatusReport {
        lines,
        runs_hook: cursor.is_running() && broken.is_none(),
    }
}

#[cfg(test)]
mod tests;
