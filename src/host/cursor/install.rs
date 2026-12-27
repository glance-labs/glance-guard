//! Registers the hook in Cursor's user hooks file, and says whether Cursor will
//! run it.
//!
//! Cursor is on the machine when `~/.cursor` is. A managed install is Claude
//! Code's alone, so it leaves Cursor's files as they are.

use super::EVENTS;
use crate::config::HOST_HOOK_TIMEOUT_S;
use crate::install::{
    Binary, Installed, Uninstalled, durable_program, hook_list, identify, quote, read_settings,
    registered_program, save, this_program, write_whole,
};
use crate::machine::{self, Machine};
use serde_json::{Value, json};
use std::path::Path;

/// Whether Cursor will call the guard.
pub(crate) struct Status {
    /// The hooks file the guard writes.
    pub(crate) file: String,
    /// The program the first guard hook names, or `None` when there is none.
    pub(crate) hook: Option<(String, Binary)>,
    /// The events that have no guard hook.
    pub(crate) missing: Vec<&'static str>,
}

impl Status {
    pub(crate) fn is_running(&self) -> bool {
        let found = |(_, binary): &(String, Binary)| *binary != Binary::Missing;
        self.hook.as_ref().is_some_and(found) && self.missing.is_empty()
    }
}

/// Registers this binary for each event the guard reads, in place of any earlier
/// registration. `None` when there is no Cursor to install into.
pub(crate) fn install(machine: &Machine, managed: bool) -> Result<Option<Installed>, String> {
    install_from(machine, &std::env::temp_dir(), managed)
}

/// [`install`], refusing a binary under `temp`, which a test moves.
fn install_from(
    machine: &Machine,
    temp: &Path,
    managed: bool,
) -> Result<Option<Installed>, String> {
    if managed || !found(machine) {
        return Ok(None);
    }
    let program = durable_program(machine, temp)?;
    let file = hooks_file(machine);
    let mut settings = read_settings(&file)?.unwrap_or_default();
    settings.entry("version").or_insert(json!(1));
    let hook = json!({
        "command": command(&program, machine.given_state_dir()),
        "timeout": HOST_HOOK_TIMEOUT_S,
    });
    for event in EVENTS {
        let entries = hook_list(&mut settings, event, &file)?;
        entries.retain(|entry| registered_program(entry, &program).is_none());
        entries.push(hook.clone());
    }
    let backup = save(machine, &file, settings)?;
    Ok(Some(Installed {
        settings: file,
        backup,
    }))
}

/// Takes the guard's hooks out of Cursor's hooks file, and nothing else.
pub(crate) fn uninstall(machine: &Machine, managed: bool) -> Result<Option<Uninstalled>, String> {
    let file = hooks_file(machine);
    if managed || !found(machine) {
        return Ok(None);
    }
    let mut removed = 0;
    if let Some(mut settings) = read_settings(&file)? {
        let this = this_program(machine);
        let hooks = settings.get_mut("hooks").and_then(Value::as_object_mut);
        for entries in hooks.into_iter().flat_map(|hooks| hooks.values_mut()) {
            if let Some(entries) = entries.as_array_mut() {
                let before = entries.len();
                entries.retain(|entry| registered_program(entry, &this).is_none());
                removed += before - entries.len();
            }
        }
        if removed > 0 {
            write_whole(&file, settings)
                .map_err(|error| format!("Could not write {file}: {error}. It was not changed."))?;
        }
    }
    Ok(Some(Uninstalled {
        settings: file,
        removed,
    }))
}

/// `None` when Cursor is not on the machine.
pub(crate) fn status(machine: &Machine) -> Option<Status> {
    if !found(machine) {
        return None;
    }
    let file = hooks_file(machine);
    let hooks = guard_hooks(machine, &file);
    let missing = EVENTS
        .into_iter()
        .filter(|event| !hooks.iter().any(|(on, _)| on == event))
        .collect();
    let hook = hooks.into_iter().next().map(|(_, (program, _))| {
        let binary = identify(machine, &program, &this_program(machine));
        (program, binary)
    });
    Some(Status {
        file,
        hook,
        missing,
    })
}

/// The guard's hooks in Cursor's hooks file: each one's program, and what its
/// command passes besides `hook`.
pub(crate) fn installed_hooks(machine: &Machine) -> Vec<(String, Vec<String>)> {
    let hooks = guard_hooks(machine, &hooks_file(machine)).into_iter();
    hooks.map(|(_, found)| found).collect()
}

/// The guard's hooks in `file`, each with the event it is on.
fn guard_hooks(machine: &Machine, file: &str) -> Vec<(String, (String, Vec<String>))> {
    let settings = read_settings(file).ok().flatten();
    let hooks = settings.as_ref().and_then(|settings| settings.get("hooks"));
    let this = this_program(machine);
    let on = |event: &str| {
        let entries = hooks.and_then(|hooks| hooks.get(event)?.as_array());
        let found = entries.into_iter().flatten();
        let found = found.filter_map(|entry| registered_program(entry, &this));
        found
            .map(|found| (event.to_owned(), found))
            .collect::<Vec<_>>()
    };
    EVENTS.into_iter().flat_map(on).collect()
}

fn found(machine: &Machine) -> bool {
    Path::new(&cursor_dir(machine)).is_dir()
}

fn cursor_dir(machine: &Machine) -> String {
    machine::resolve(&machine.home, ".cursor")
}

/// Cursor reads the user's hooks from here, and `install` writes them here.
fn hooks_file(machine: &Machine) -> String {
    machine::resolve(&cursor_dir(machine), "hooks.json")
}

/// The hook's command. Cursor hands it to a shell: PowerShell on Windows, which
/// runs a quoted path only after `&`.
fn command(program: &str, state_dir: Option<&str>) -> String {
    let mut words = vec![program, "hook"];
    words.extend(state_dir.iter().flat_map(|dir| ["--state-dir", dir]));
    match cfg!(windows) {
        true => {
            let quoted = words
                .iter()
                .map(|word| format!("'{}'", word.replace('\'', "''")));
            format!("& {}", quoted.collect::<Vec<_>>().join(" "))
        }
        false => words.into_iter().map(quote).collect::<Vec<_>>().join(" "),
    }
}

#[cfg(test)]
mod tests;
