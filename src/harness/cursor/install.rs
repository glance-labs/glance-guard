//! Registers the hook in Cursor's hooks file, the user's or the one for every user
//! of the machine, and says whether Cursor will run it.
//!
//! Cursor is on the machine when `~/.cursor` is. It never sets `failClosed`, so a
//! guard that fails defers to Cursor (ADR-0033). A managed install edits the
//! machine's file, which an administrator may also use (ADR-0036).

mod comments;

use super::EVENTS;
use crate::config::HARNESS_HOOK_TIMEOUT_S;
use crate::install::{
    Binary, Installed, ReadSettings, Uninstalled, admin_rights_hint, durable_program, for_shell,
    hook_command_state_dir, hook_list, identify, read_settings_as, read_settings_bytes,
    registered_program, save, save_managed_settings, this_program, to_text, write_whole,
};
use crate::machine::{self, Machine};
use crate::surface::{CURSOR_DIR, CURSOR_MANAGED_DIR};
use comments::{edit_hooks, without_comments};
use serde_json::{Map, Value, json};
use std::fs;
use std::path::Path;

/// Whether Cursor will call the guard.
pub(crate) struct Status {
    /// The file the hook is in, or the one a plain `install` would write.
    pub(crate) file: String,
    /// Whether that file is the one for every user of the machine.
    pub(crate) managed: bool,
    /// The user's hooks file, when it holds the guard's hook beside a managed one.
    pub(crate) duplicate_in: Option<String>,
    /// The program the first guard hook names, or `None` when there is none.
    pub(crate) hook: Option<(String, Binary)>,
    /// What that hook's command passes besides `hook`.
    pub(crate) arguments: Vec<String>,
    /// The events that have no guard hook.
    pub(crate) missing: Vec<&'static str>,
    /// The file is there, and Cursor cannot read it.
    pub(crate) unreadable: bool,
}

impl Status {
    pub(crate) fn is_running(&self) -> bool {
        let found = |(_, binary): &(String, Binary)| *binary != Binary::Missing;
        self.hook.as_ref().is_some_and(found) && self.missing.is_empty()
    }
}

/// Registers this binary for each event the guard reads, in place of any earlier
/// registration. With `managed`, in the file for every user of the machine, and the
/// user's own is left alone.
pub(crate) fn install(machine: &Machine, managed: bool) -> Result<Installed, String> {
    install_in(machine, managed.then_some(CURSOR_MANAGED_DIR))
}

/// [`install`] into `managed_dir`, which a test moves.
fn install_in(machine: &Machine, managed_dir: Option<&str>) -> Result<Installed, String> {
    let state_dir = hook_command_state_dir(machine, managed_dir.is_some())?;
    let program = durable_program(machine)?;
    let file = managed_dir.map_or_else(|| user_hooks_file(machine), managed_hooks_file);
    // Cursor has to read the file too, or it would never see the hook.
    let read_by_cursor = read_as_cursor(&file)?;
    let read = read_settings_bytes(&file).unwrap_or(read_by_cursor);
    let (bytes, settings) = read.unzip();
    let mut settings = settings.unwrap_or_default();
    settings.entry("version").or_insert(json!(1));
    let hook = json!({
        "command": command(&program, state_dir),
        "timeout": HARNESS_HOOK_TIMEOUT_S,
    });
    for event in EVENTS {
        let entries = hook_list(&mut settings, event, &file)?;
        entries.retain(|entry| registered_program(entry, &program).is_none());
        entries.push(hook.clone());
    }
    let save_hooks = if managed_dir.is_some() {
        save_managed_settings
    } else {
        save
    };
    let text = changed_text(&file, bytes.as_deref(), settings, &program, Some(&hook))?;
    let backup = save_hooks(machine, &file, bytes, &text)?;
    Ok(Installed {
        settings: file,
        backup,
    })
}

/// Takes the guard's hooks out of Cursor's hooks file, and nothing else. With
/// `managed`, out of the file for every user of the machine.
pub(crate) fn uninstall(machine: &Machine, managed: bool) -> Result<Uninstalled, String> {
    uninstall_from(machine, managed.then_some(CURSOR_MANAGED_DIR))
}

fn uninstall_from(machine: &Machine, managed_dir: Option<&str>) -> Result<Uninstalled, String> {
    let file = managed_dir.map_or_else(|| user_hooks_file(machine), managed_hooks_file);
    let mut removed = 0;
    let read = read_settings_bytes(&file).or_else(|_| read_as_cursor(&file))?;
    if let Some((bytes, mut settings)) = read {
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
            let text = changed_text(&file, Some(&bytes), settings, &this, None)?;
            write_whole(&file, &text).map_err(|error| {
                let hint = managed_dir.map(|_| admin_rights_hint(machine, &error));
                let hint = hint.unwrap_or_default();
                format!("Could not write {file}: {error}. It was not changed.{hint}")
            })?;
        }
    }
    Ok(Uninstalled {
        settings: file,
        removed,
    })
}

/// `None` when Cursor is not on the machine.
pub(crate) fn status(machine: &Machine) -> Option<Status> {
    status_in(machine, CURSOR_MANAGED_DIR)
}

fn status_in(machine: &Machine, managed_dir: &str) -> Option<Status> {
    if !found(machine) {
        return None;
    }
    let (managed_file, user_file) = (managed_hooks_file(managed_dir), user_hooks_file(machine));
    let mut hooks = guard_hooks_in(machine, &managed_file);
    let managed = !hooks.is_empty();
    let read = read_as_cursor(&user_file);
    let unreadable = !managed && read.is_err();
    let user_hooks = guard_hooks(machine, read.ok().flatten());
    let runs_twice = managed && !user_hooks.is_empty();
    hooks.extend(user_hooks);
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
        managed,
        duplicate_in: runs_twice.then(|| user_file.clone()),
        file: if managed { managed_file } else { user_file },
        hook,
        arguments,
        missing,
    })
}

/// The machine's hooks file, when the guard's hook is in it.
pub(crate) fn managed_hook_file(machine: &Machine) -> Option<String> {
    let file = managed_hooks_file(CURSOR_MANAGED_DIR);
    (!guard_hooks_in(machine, &file).is_empty()).then_some(file)
}

/// The guard's hooks in the two files `install` writes, the managed one first: each
/// one's program, and what its command passes besides `hook`.
pub(crate) fn installed_hooks(machine: &Machine) -> Vec<(String, Vec<String>)> {
    let files = [
        managed_hooks_file(CURSOR_MANAGED_DIR),
        user_hooks_file(machine),
    ];
    let hooks = files.iter().flat_map(|file| guard_hooks_in(machine, file));
    hooks.map(|(_, found)| found).collect()
}

/// A guard hook's event, with the guard's program and arguments in it.
type GuardHook = (&'static str, (String, Vec<String>));

/// The guard's hooks in one hooks file, none when Cursor cannot read it.
fn guard_hooks_in(machine: &Machine, file: &str) -> Vec<GuardHook> {
    guard_hooks(machine, read_as_cursor(file).ok().flatten())
}

fn guard_hooks(machine: &Machine, read: Option<ReadSettings>) -> Vec<GuardHook> {
    let hooks = read
        .as_ref()
        .and_then(|(_, settings)| settings.get("hooks"));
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
fn user_hooks_file(machine: &Machine) -> String {
    machine::resolve(&cursor_dir(machine), "hooks.json")
}

/// Cursor reads this one for every user of the machine, beside the user's own.
fn managed_hooks_file(managed_dir: &str) -> String {
    machine::resolve(managed_dir, "hooks.json")
}

/// The hooks file as Cursor reads it, comments and all.
fn read_as_cursor(file: &str) -> Result<Option<ReadSettings>, String> {
    let read = read_settings_as(file, without_comments);
    let commented = || fs::read(file).is_ok_and(|bytes| *without_comments(&bytes) != *bytes);
    read.map_err(|why| match commented() {
        true => format!(
            "{file} is not a JSON object once Cursor takes its comments out,\n\
             so it was not changed. Cursor takes a // or /* as the start of a comment,\n\
             even inside quotes, as in a URL, or inside another comment.\n\
             Fix the file, then run this again."
        ),
        false => why,
    })
}

/// The text of a changed hooks file. One with comments is edited in place, as they
/// would be lost if it were written anew from `settings`.
fn changed_text(
    file: &str,
    bytes: Option<&[u8]>,
    settings: Map<String, Value>,
    this: &str,
    new_hook: Option<&Value>,
) -> Result<String, String> {
    let is_json = |bytes: &[u8]| {
        *without_comments(bytes) == *bytes || serde_json::from_slice::<Value>(bytes).is_ok()
    };
    let Some(bytes) = bytes.filter(|bytes| !is_json(bytes)) else {
        return Ok(to_text(settings));
    };
    let is_ours = |hook: &Value| registered_program(hook, this).is_some();
    let events = if new_hook.is_some() { &EVENTS[..] } else { &[] };
    let text = std::str::from_utf8(bytes).ok();
    let edited = text.and_then(|text| edit_hooks(text, is_ours, new_hook, events, &settings));
    edited.ok_or_else(|| {
        format!(
            "{file} has comments, and the guard could not keep them, so it was not changed.\n\
             Take the comments out, then run this again."
        )
    })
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
