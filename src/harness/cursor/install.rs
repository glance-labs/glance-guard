//! Registers the hook in Cursor's user hooks file, and says whether Cursor will
//! run it.
//!
//! Cursor is on the machine when `~/.cursor` is. A managed install is Claude
//! Code's alone, so it leaves Cursor's files as they are.

use super::EVENTS;
use crate::config::HARNESS_HOOK_TIMEOUT_S;
use crate::install::{
    Binary, Installed, Uninstalled, durable_program, for_shell, hook_list, identify, read_settings,
    read_settings_bytes, registered_program, save, this_program, write_whole,
};
use crate::machine::{self, Machine};
use crate::surface::CURSOR_DIR;
use serde_json::{Map, Value, json};
use std::path::Path;

/// Whether Cursor will call the guard.
pub(crate) struct Status {
    /// The hooks file the guard writes.
    pub(crate) file: String,
    /// The program the first guard hook names, or `None` when there is none.
    pub(crate) hook: Option<(String, Binary)>,
    /// What that hook's command passes besides `hook`.
    pub(crate) arguments: Vec<String>,
    /// The events that have no guard hook.
    pub(crate) missing: Vec<&'static str>,
    /// The file is there, and `install` cannot read it.
    pub(crate) unreadable: bool,
}

impl Status {
    pub(crate) fn is_running(&self) -> bool {
        let found = |(_, binary): &(String, Binary)| *binary != Binary::Missing;
        self.hook.as_ref().is_some_and(found) && self.missing.is_empty()
    }
}

/// Registers this binary for each event the guard reads, in place of any earlier
/// registration. `None` for a managed install, which is Claude Code's alone.
pub(crate) fn install(machine: &Machine, managed: bool) -> Result<Option<Installed>, String> {
    install_from(machine, &std::env::temp_dir(), managed)
}

/// [`install`], refusing a binary under `temp`, which a test moves.
fn install_from(
    machine: &Machine,
    temp: &Path,
    managed: bool,
) -> Result<Option<Installed>, String> {
    if managed {
        return Ok(None);
    }
    let program = durable_program(machine, temp)?;
    let file = hooks_file(machine);
    let (bytes, settings) = read_settings_bytes(&file)?.unzip();
    let mut settings = settings.unwrap_or_default();
    settings.entry("version").or_insert(json!(1));
    let hook = json!({
        "command": command(&program, machine.given_state_dir()),
        "timeout": HARNESS_HOOK_TIMEOUT_S,
    });
    for event in EVENTS {
        let entries = hook_list(&mut settings, event, &file)?;
        entries.retain(|entry| registered_program(entry, &program).is_none());
        entries.push(hook.clone());
    }
    let backup = save(machine, &file, bytes, settings)?;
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
    let read = read_settings(&file);
    let unreadable = read.is_err();
    let hooks = guard_hooks(machine, read.ok().flatten().as_ref());
    let missing = EVENTS
        .into_iter()
        .filter(|event| !hooks.iter().any(|(on, _)| on == event))
        .collect();
    let first = hooks.into_iter().next().map(|(_, found)| found);
    let (hook, arguments) = match first {
        Some((program, arguments)) => {
            let binary = identify(machine, &program, &this_program(machine));
            (Some((program, binary)), arguments)
        }
        None => (None, Vec::new()),
    };
    Some(Status {
        unreadable,
        file,
        hook,
        arguments,
        missing,
    })
}

/// The guard's hooks in Cursor's hooks file: each one's program, and what its
/// command passes besides `hook`.
pub(crate) fn installed_hooks(machine: &Machine) -> Vec<(String, Vec<String>)> {
    let settings = read_settings(&hooks_file(machine)).ok().flatten();
    let hooks = guard_hooks(machine, settings.as_ref()).into_iter();
    hooks.map(|(_, found)| found).collect()
}

/// The guard's hooks in Cursor's hooks file, each with the event it is on.
fn guard_hooks(
    machine: &Machine,
    settings: Option<&Map<String, Value>>,
) -> Vec<(&'static str, (String, Vec<String>))> {
    let hooks = settings.and_then(|settings| settings.get("hooks"));
    let this = this_program(machine);
    let on = |event: &'static str| {
        let entries = hooks.and_then(|hooks| hooks.get(event)?.as_array());
        let found = entries.into_iter().flatten();
        let found = found.filter_map(|entry| registered_program(entry, &this));
        found.map(|found| (event, found)).collect::<Vec<_>>()
    };
    EVENTS.into_iter().flat_map(on).collect()
}

/// Cursor is on the machine.
pub(crate) fn found(machine: &Machine) -> bool {
    Path::new(&cursor_dir(machine)).is_dir()
}

fn cursor_dir(machine: &Machine) -> String {
    machine::resolve(&machine.home, CURSOR_DIR)
}

/// Cursor reads the user's hooks from here, and `install` writes them here.
fn hooks_file(machine: &Machine) -> String {
    machine::resolve(&cursor_dir(machine), "hooks.json")
}

/// The hook's command, as Cursor writes Claude Code's hook for the same program.
/// Cursor then drops that one, and runs the guard once on a call. It adds the
/// `&` PowerShell needs before a quoted program itself.
fn command(program: &str, state_dir: Option<&str>) -> String {
    let program = for_shell(program);
    let mut words = vec![program.as_str(), "hook"];
    words.extend(state_dir.iter().flat_map(|dir| ["--state-dir", dir]));
    let quoted: Vec<String> = words.into_iter().map(quote_word).collect();
    quoted.join(" ")
}

/// One word, quoted as Cursor quotes it. A `'` goes in double quotes when they
/// keep the word as it is, which sh, PowerShell and the guard's own reading agree on.
fn quote_word(word: &str) -> String {
    match is_bare(word) {
        true => word.to_owned(),
        false if word.contains('\'') && is_literal_in_double_quotes(word) => format!("\"{word}\""),
        false if cfg!(windows) => format!("'{}'", word.replace('\'', "''")),
        false => format!("'{}'", word.replace('\'', r"'\''")),
    }
}

/// Double quotes keep `word` as it is: no `$`, backtick, `"`, control character,
/// `\\` or backslash at the end.
fn is_literal_in_double_quotes(word: &str) -> bool {
    let special = |c: char| c.is_control() || "$`\"".contains(c);
    let escapes = word.contains(r"\\") || word.ends_with('\\');
    !word.chars().any(special) && !escapes
}

/// A word Cursor leaves unquoted.
fn is_bare(word: &str) -> bool {
    let plain = |c: char| c.is_ascii_alphanumeric() || "_./:=+-".contains(c);
    !word.is_empty()
        && word.chars().all(plain)
        && !word.starts_with('=')
        && !(word.starts_with('-') && word.contains('.'))
}

#[cfg(test)]
mod tests;
