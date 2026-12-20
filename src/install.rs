//! Registers the hook in Claude Code's settings, and says whether it is on.
//!
//! The settings file is the owner's. Every key and hook the guard did not write
//! stays, a file it cannot read is never written, and a write is whole or does
//! not happen. An `Err` is a message for the owner.

mod hooks_off;

pub(crate) use hooks_off::{HooksOff, NOT_CHECKED, Unreadable};

use crate::machine::{self, Machine};
use crate::{surface, text};
use serde_json::{Map, Value, json};
use std::fs::{self, DirBuilder, OpenOptions};
use std::io::{self, ErrorKind, Write};
use std::path::Path;

/// How long Claude Code waits for the hook, in seconds. The hook gives up before that.
const TIMEOUT_S: u32 = 15;

pub(crate) struct Installed {
    pub(crate) settings: String,
    pub(crate) backup: Option<String>,
}

pub(crate) struct Uninstalled {
    pub(crate) settings: String,
    pub(crate) removed: usize,
}

/// Whether Claude Code will call the guard from one directory.
pub(crate) struct Status {
    pub(crate) settings: String,
    /// The program the hook names, or `None` when there is no hook.
    pub(crate) hook: Option<(String, Binary)>,
    /// What the hook's command passes besides `hook`.
    pub(crate) hook_arguments: Vec<String>,
    pub(crate) hooks_off: HooksOff,
}

/// What the program a hook names turned out to be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Binary {
    This,
    Other,
    Missing,
    /// Where it is depends on the `PATH` or the directory Claude Code has.
    Unknown,
}

impl Status {
    pub(crate) fn is_running(&self) -> bool {
        let found = |(_, binary): &(String, Binary)| *binary != Binary::Missing;
        self.hook.as_ref().is_some_and(found) && self.hooks_off.stopped_by.is_none()
    }
}

/// Registers this binary as the hook, in place of any earlier registration. A
/// state directory the owner gave goes in the hook's command.
pub(crate) fn install(machine: &Machine) -> Result<Installed, String> {
    install_from(machine, &std::env::temp_dir())
}

/// [`install`], refusing a binary under `temp`. A test passes another folder, as its
/// scratch folders are under the real temporary directory.
fn install_from(machine: &Machine, temp: &Path) -> Result<Installed, String> {
    let program = durable_program(machine, temp)?;
    let file = settings_file(machine);
    let mut settings = read_settings(&file)?.unwrap_or_default();
    let entries = pre_tool_use(&mut settings, &file)?;
    remove_ours(entries, &program);
    entries.push(json!({
        "matcher": "*",
        "hooks": [{ "type": "command", "command": hook_command(&program, machine.given_state_dir()), "timeout": TIMEOUT_S }],
    }));

    let failed = |error| format!("Could not write {file}: {error}. It was not changed.");
    if let Some(dir) = Path::new(&file).parent() {
        fs::create_dir_all(dir).map_err(failed)?;
    }
    make_state_dir(&machine.glance_home).map_err(failed)?;
    let mut backup = None;
    if Path::new(&file).exists() {
        let copy = format!("{file}.glance-backup-{}", machine.now_ms);
        fs::copy(&file, &copy).map_err(failed)?;
        backup = Some(copy);
    }
    write_whole(&file, settings).map_err(failed)?;
    Ok(Installed {
        settings: file,
        backup,
    })
}

/// Removes the guard's own hook and nothing else.
pub(crate) fn uninstall(machine: &Machine) -> Result<Uninstalled, String> {
    let file = settings_file(machine);
    let mut removed = 0;
    if let Some(mut settings) = read_settings(&file)? {
        let entries = settings
            .get_mut("hooks")
            .and_then(|hooks| hooks.get_mut("PreToolUse"));
        removed = entries
            .and_then(Value::as_array_mut)
            .map_or(0, |entries| remove_ours(entries, &this_program(machine)));
        if removed > 0 {
            write_whole(&file, settings)
                .map_err(|error| format!("Could not write {file}: {error}. It was not changed."))?;
        }
    }
    Ok(Uninstalled {
        settings: file,
        removed,
    })
}

/// `cwd` is the directory Claude Code would start in, with its symlinks resolved.
pub(crate) fn status(machine: &Machine, cwd: &str) -> Status {
    let settings = settings_file(machine);
    let home = machine::canonical(&machine.home);
    let hooks_off = hooks_off::check(&hooks_off::Places {
        cwd,
        home: &home,
        managed: hooks_off::MANAGED_DIR,
        user: &surface::claude_config_dir(machine),
    });
    let (hook, hook_arguments) = match installed_hook(machine) {
        Some((program, arguments)) => {
            let binary = identify(machine, &program, &this_program(machine));
            (Some((program, binary)), arguments)
        }
        None => (None, Vec::new()),
    };
    Status {
        settings,
        hook,
        hook_arguments,
        hooks_off,
    }
}

/// The guard hook that counts: the first in the user's settings.
pub(crate) fn installed_hook(machine: &Machine) -> Option<(String, Vec<String>)> {
    installed_hooks(machine).into_iter().next()
}

/// The guard's hooks in the user's settings, the one file `install` writes: each
/// one's program, and what its command passes besides `hook`. Project settings
/// are never read, so a repository cannot change the answer.
pub(crate) fn installed_hooks(machine: &Machine) -> Vec<(String, Vec<String>)> {
    let settings = read_settings(&settings_file(machine)).ok().flatten();
    let entries = settings
        .as_ref()
        .and_then(|settings| settings.get("hooks")?.get("PreToolUse")?.as_array());
    let hooks = entries
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.get("hooks")?.as_array())
        .flatten();
    let this = this_program(machine);
    hooks
        .filter_map(|hook| registered_program(hook, &this))
        .collect()
}

/// Claude Code reads the user's settings from here, and `install` writes them here.
fn settings_file(machine: &Machine) -> String {
    machine::resolve(&surface::claude_config_dir(machine), "settings.json")
}

fn this_program(machine: &Machine) -> String {
    let program = machine.executable.as_deref().unwrap_or_default();
    machine::resolve(&machine.process_dir, program)
}

/// [`this_program`], unless the file there will not last.
///
/// Claude Code lets every call through when the hook's file is gone, and says
/// nothing the owner would notice (ADR-0002).
fn durable_program(machine: &Machine, temp: &Path) -> Result<String, String> {
    let program = this_program(machine);
    // A path that is not Unicode was changed on the way here, so it names no file.
    if !Path::new(&program).is_file() {
        return Err(format!(
            "Refusing to install: cannot tell where this copy of glance-guard is ({program})."
        ));
    }
    let state_dir = machine
        .given_state_dir()
        .map(|dir| format!(" --state-dir {}", quote(dir)));
    let state_dir = state_dir.unwrap_or_default();
    match short_lived_place(&program, temp) {
        None => Ok(program),
        Some(place) => Err(format!(
            "Refusing to install: this copy of glance-guard is running from {place},\n\
             which can be deleted without warning. The hook would be written into your\n\
             settings pointing at a file that later disappears, and the guard would\n\
             stop running without telling you.\n\n\
             Install it durably first, then install the hook:\n\n\
             \x20 cargo install glance-guard --locked\n\
             \x20 glance-guard guard install{state_dir}\n\n\
             Or move the binary to a path that will not change, such as\n\
             ~/.local/bin/glance-guard, and run `guard install` from there."
        )),
    }
}

/// What to call the folder `program` is in when its files do not last.
fn short_lived_place(program: &str, temp: &Path) -> Option<&'static str> {
    // Both spellings: on macOS the temporary directory is behind a symlink.
    let temp = temp.to_string_lossy();
    let temps = [Some(temp.to_string()), machine::real_path(&temp)];
    let programs = [Some(program.to_owned()), machine::real_path(program)];
    let under_temp = programs.iter().flatten().any(|program| {
        let mut temps = temps.iter().flatten().filter(|temp| !temp.is_empty());
        temps.any(|temp| Path::new(program).starts_with(temp))
    });
    if under_temp {
        return Some("a temporary directory");
    }
    // Cargo puts this file in a `target` folder, whatever the folder is called.
    let mut dirs = programs
        .iter()
        .flatten()
        .flat_map(|program| Path::new(program).ancestors().skip(1));
    dirs.any(|dir| dir.join("CACHEDIR.TAG").is_file())
        .then_some("a build or cache folder")
}

/// A program's path as a shell reads it. Windows takes `/` too, and a shell drops `\`.
fn for_shell(program: &str) -> String {
    match cfg!(windows) {
        true => program.replace('\\', "/"),
        false => program.to_owned(),
    }
}

/// The hook's command. Claude Code gives it to a shell, which is Git Bash on Windows.
fn hook_command(program: &str, state_dir: Option<&str>) -> String {
    let mut command = format!("{} hook", quote(&for_shell(program)));
    if let Some(dir) = state_dir {
        command = format!("{command} --state-dir {}", quote(&for_shell(dir)));
    }
    command
}

/// `word` as one word for a shell.
pub(crate) fn quote(word: &str) -> String {
    let plain = |c: char| c.is_ascii_alphanumeric() || "/._-+:@".contains(c);
    if word.chars().all(plain) {
        return word.to_owned();
    }
    let mut quoted = String::new();
    for c in word.chars() {
        if ESCAPED.contains(&c) {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    format!("\"{quoted}\"")
}

/// What a backslash makes literal between double quotes.
const ESCAPED: [char; 4] = ['"', '\\', '$', '`'];

/// The guard's program in a hook's command, and its other words up to a redirect
/// or the next command. `None` when it is another tool's hook.
///
/// `this` is the running binary, which the owner may have given another name.
fn registered_program(hook: &Value, this: &str) -> Option<(String, Vec<String>)> {
    let words = words(hook.get("command")?.as_str()?);
    let is_guard = |program: &str| {
        let name = program.rsplit(['/', '\\']).next().unwrap_or_default();
        let name = name.to_ascii_lowercase();
        ["glance-guard", "glance-guard.exe"].contains(&name.as_str()) || program == for_shell(this)
    };
    let operator = |word: &&String| {
        let word = word.trim_start_matches(|c: char| c.is_ascii_digit());
        word.starts_with(['<', '>', '|', ';', '&'])
    };
    words.iter().enumerate().find_map(|(at, program)| {
        if !is_guard(program) {
            return None;
        }
        let after = words[at + 1..].iter().take_while(|word| !operator(word));
        let mut arguments: Vec<String> = after.cloned().collect();
        arguments.remove(hook_position(&arguments)?);
        Some((program.clone(), arguments))
    })
}

/// Where `hook` is in the words after the guard's program. Only `--state-dir`
/// may come before it, as the binary reads its arguments. A last `hook` that the
/// flag would take as its path still counts, so the hook refuses the missing path.
pub(crate) fn hook_position(words: &[String]) -> Option<usize> {
    let mut at = 0;
    loop {
        if *words.get(at)? == "hook" {
            return Some(at);
        }
        let (path, taken) = state_dir_flag(&words[at..])?;
        if taken == 2 && path == Some("hook") && at + 2 == words.len() {
            return Some(at + 1);
        }
        at += taken;
    }
}

/// The `--state-dir` flag at the start of `words`, in either spelling: its path,
/// if it has one, and how many words it takes. `None` when it is not the flag.
pub(crate) fn state_dir_flag(words: &[String]) -> Option<(Option<&str>, usize)> {
    let first = words.first()?;
    if first == "--state-dir" {
        return Some((words.get(1).map(String::as_str), 2));
    }
    let joined = first.strip_prefix("--state-dir=")?;
    Some((Some(joined), 1))
}

/// A command's words with their quotes taken off, as far as [`hook_command`]
/// needs: the owner may have put a variable in front of it or a redirect behind.
fn words(command: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut quote = None;
    let mut rest = command.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            '\\' if quote != Some('\'') => {
                let next = rest
                    .next_if(|next| ESCAPED.contains(next) || (quote.is_none() && *next == ' '));
                word.get_or_insert_default().push(next.unwrap_or(c));
            }
            '"' | '\'' if quote.is_none() => {
                quote = Some(c);
                word.get_or_insert_default();
            }
            c if quote == Some(c) => quote = None,
            c if quote.is_none() && c.is_whitespace() => words.extend(word.take()),
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    words
}

fn identify(machine: &Machine, program: &str, this: &str) -> Binary {
    if program == for_shell(this) {
        return Binary::This;
    }
    if surface::is_cwd_relative(machine, program) {
        return Binary::Unknown;
    }
    match surface::resolve(machine, program, &machine.process_dir) {
        Err(_) => Binary::Unknown,
        Ok(path) if !Path::new(&path).is_file() => Binary::Missing,
        Ok(path) if machine::real_path(this).is_some_and(|this| this == path) => Binary::This,
        Ok(_) => Binary::Other,
    }
}

/// Takes the guard's hooks out of `entries`, and says how many there were.
fn remove_ours(entries: &mut Vec<Value>, this: &str) -> usize {
    let mut removed = 0;
    entries.retain_mut(|entry| {
        let Some(hooks) = entry.get_mut("hooks").and_then(Value::as_array_mut) else {
            return true;
        };
        let before = hooks.len();
        hooks.retain(|hook| registered_program(hook, this).is_none());
        removed += before - hooks.len();
        // The owner may have added a hook of their own next to the guard's.
        hooks.len() == before || !hooks.is_empty()
    });
    removed
}

/// The list the hook goes in, made when the settings have none.
fn pre_tool_use<'a>(
    settings: &'a mut Map<String, Value>,
    file: &str,
) -> Result<&'a mut Vec<Value>, String> {
    let wrong = |key: &str, kind: &str| {
        format!("{key} in {file} is not {kind}, so the file was not changed.")
    };
    let hooks = settings.entry("hooks").or_insert(Value::Null);
    if hooks.is_null() {
        *hooks = json!({});
    }
    let hooks = hooks.as_object_mut();
    let hooks = hooks.ok_or_else(|| wrong("`hooks`", "an object"))?;
    let entries = hooks.entry("PreToolUse").or_insert(Value::Null);
    if entries.is_null() {
        *entries = json!([]);
    }
    let entries = entries.as_array_mut();
    entries.ok_or_else(|| wrong("`hooks.PreToolUse`", "a list"))
}

/// The settings, or `None` when there are none yet. Anything else that cannot be
/// read in full is an error, because a write would lose it.
fn read_settings(file: &str) -> Result<Option<Map<String, Value>>, String> {
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        // A link to a file that is gone is somebody's setup, and a write would break it.
        Err(error)
            if error.kind() == ErrorKind::NotFound && fs::symlink_metadata(file).is_err() =>
        {
            return Ok(None);
        }
        Err(error) => return Err(format!("Could not read {file}: {error}.")),
    };
    let is_blank = std::str::from_utf8(&bytes).is_ok_and(|text| text::trim(text).is_empty());
    if is_blank {
        return Ok(Some(Map::new()));
    }
    serde_json::from_slice(&bytes).map(Some).map_err(|error| {
        format!(
            "{file} cannot be read as a JSON object ({error}),\n\
             so it was not changed. Fix the file, then run this again."
        )
    })
}

/// Only the owner can read the guard's state.
fn make_state_dir(dir: &str) -> io::Result<()> {
    let mut builder = DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Replaces the settings file in one step, so that a crash leaves the old one or the new one.
fn write_whole(file: &str, settings: Map<String, Value>) -> io::Result<()> {
    let text = serde_json::to_string_pretty(&Value::Object(settings))? + "\n";
    // Replacing a link would cut the file off from the dotfiles it lives in.
    let target = machine::real_path(file).unwrap_or_else(|| file.to_owned());
    let old = fs::metadata(&target).ok();
    if old.as_ref().is_some_and(|old| old.permissions().readonly()) {
        return Err(io::Error::new(
            ErrorKind::PermissionDenied,
            "it is read-only",
        ));
    }
    let draft = format!("{target}.glance-{}.tmp", std::process::id());
    let written = write_draft(&draft, &text, old).and_then(|()| fs::rename(&draft, &target));
    if written.is_err() {
        let _ = fs::remove_file(&draft);
    }
    written
}

/// Writes `text` to a new file that has the old one's owner and permissions.
fn write_draft(draft: &str, text: &str, old: Option<fs::Metadata>) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    // Settings can hold keys, so nobody else may read the draft either.
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(draft)?;
    file.write_all(text.as_bytes())?;
    if let Some(old) = old {
        // Under `sudo` the file would otherwise end up as root's.
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, fchown};
            let _ = fchown(&file, Some(old.uid()), Some(old.gid()));
        }
        file.set_permissions(old.permissions())?;
    }
    file.sync_all()
}

#[cfg(test)]
mod tests;
