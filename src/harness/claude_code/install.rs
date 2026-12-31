//! Registers the hook in Claude Code's settings, and says whether Claude Code
//! will run it.
//!
//! A managed install writes a file of the guard's own among the managed settings,
//! where no project's `disableAllHooks` reaches the hook (ADR-0030).

mod hooks_off;

pub(crate) use hooks_off::{EnvValue, HooksOff, MOST_NAMES, NOT_CHECKED, Unreadable};

use crate::config::HARNESS_HOOK_TIMEOUT_S;
use crate::install::{
    Binary, Installed, Start, Uninstalled, durable_program, for_shell, identify, make_state_dir,
    quote, read_settings, read_settings_bytes, registered_program, start, this_program,
    write_whole,
};
use crate::machine::{self, Machine, StateDirFrom};
use crate::surface::{self, MANAGED_DIR};
use serde_json::{Map, Value, json};
use std::fs;
use std::io::{self, ErrorKind, Write};
use std::path::Path;

/// Whether Claude Code will call the guard from one directory.
pub(crate) struct Status {
    /// The file the hook is in, or the one a plain `install` would write.
    pub(crate) settings: String,
    /// Whether the hook is in the managed settings.
    pub(crate) managed: bool,
    /// The program the hook names, or `None` when there is no hook.
    pub(crate) hook: Option<(String, Binary)>,
    /// What the hook's command passes besides `hook`.
    pub(crate) hook_arguments: Vec<String>,
    /// How a hook that a shell starts is started, and the command that replaces it.
    pub(crate) replace_with: Option<(Start, &'static str)>,
    pub(crate) hooks_off: HooksOff,
}

impl Status {
    pub(crate) fn is_running(&self) -> bool {
        let found = |(_, binary): &(String, Binary)| *binary != Binary::Missing;
        self.hook.as_ref().is_some_and(found) && self.hooks_off.stopped_by.is_none()
    }
}

/// Registers this binary as the hook, in place of any earlier registration. A
/// state directory the owner gave goes in the hook's command. With `managed`, the
/// hook goes in the managed settings and the user's file is left alone.
pub(crate) fn install(machine: &Machine, managed: bool) -> Result<Installed, String> {
    install_from(
        machine,
        &std::env::temp_dir(),
        managed.then_some(MANAGED_DIR),
    )
}

/// [`install`], refusing a binary under `temp`. A test passes another folder, as its
/// scratch folders are under the real temporary directory, and its own managed folder.
fn install_from(
    machine: &Machine,
    temp: &Path,
    managed_dir: Option<&str>,
) -> Result<Installed, String> {
    if managed_dir.is_some() && machine.state_dir_from == Some(StateDirFrom::Flag) {
        return Err(
            "A managed hook runs for every user of this machine, and each keeps their \
             state in their own ~/.glance, so --managed does not take --state-dir."
                .to_owned(),
        );
    }
    let program = durable_program(machine, temp)?;
    // A managed hook is every user's, so it names no one's state directory.
    let state_dir = machine.given_state_dir().filter(|_| managed_dir.is_none());
    let entry = json!({
        "matcher": "*",
        "hooks": [hook_entry(&program, state_dir)],
    });
    if let Some(dir) = managed_dir {
        return install_managed(&managed_file(dir), &program, entry);
    }
    let file = settings_file(machine);
    let (bytes, settings) = read_settings_bytes(&file)?.unzip();
    let mut settings = settings.unwrap_or_default();
    let entries = pre_tool_use(&mut settings, &file)?;
    remove_ours(entries, &program);
    entries.push(entry);

    let failed = |error| format!("Could not write {file}: {error}. It was not changed.");
    if let Some(dir) = Path::new(&file).parent() {
        fs::create_dir_all(dir).map_err(failed)?;
    }
    make_state_dir(&machine.glance_home).map_err(failed)?;
    let mut backup = None;
    // What was read, so the backup is the file this install changed.
    if let Some(bytes) = bytes {
        let copy = format!("{file}.glance-backup-{}", machine.now_ms);
        write_backup(&copy, &bytes).map_err(failed)?;
        backup = Some(copy);
    }
    write_whole(&file, settings).map_err(failed)?;
    Ok(Installed {
        settings: file,
        backup,
    })
}

/// A copy only the owner can read: settings can hold keys.
fn write_backup(file: &str, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(bytes)
}

/// Writes the guard's own managed file whole. Nothing else is in it, so there is
/// nothing to keep, and the state directory is left to the hook: under `sudo` it
/// would be made as root's.
fn install_managed(file: &str, program: &str, entry: Value) -> Result<Installed, String> {
    let failed = |error: io::Error| {
        let hint = needs_admin(&error, program, "install");
        format!("Could not write {file}: {error}. It was not changed.{hint}")
    };
    // Made one by one, so that each new folder can be opened to its readers.
    let dirs: Vec<&Path> = Path::new(file).ancestors().skip(1).collect();
    for dir in dirs.into_iter().rev().filter(|dir| !dir.exists()) {
        fs::create_dir(dir).map_err(failed)?;
        readable_by_all(dir, 0o755).map_err(failed)?;
    }
    let mut settings = Map::new();
    settings.insert("hooks".to_owned(), json!({ "PreToolUse": [entry] }));
    write_whole(file, settings).map_err(failed)?;
    readable_by_all(Path::new(file), 0o644).map_err(failed)?;
    Ok(Installed {
        settings: file.to_owned(),
        backup: None,
    })
}

/// The guard's own file among the managed settings. Claude Code merges every
/// file in this folder, so `install` and `uninstall` touch nothing an
/// administrator wrote.
fn managed_file(managed_dir: &str) -> String {
    let drop_ins = machine::resolve(managed_dir, "managed-settings.d");
    machine::resolve(&drop_ins, "glance-guard.json")
}

/// Removes the guard's own hook and nothing else. With `managed`, the one in the
/// managed settings.
pub(crate) fn uninstall(machine: &Machine, managed: bool) -> Result<Uninstalled, String> {
    match managed {
        true => uninstall_managed(machine, &managed_file(MANAGED_DIR)),
        false => uninstall_user(machine),
    }
}

fn uninstall_managed(machine: &Machine, file: &str) -> Result<Uninstalled, String> {
    let removed = match fs::remove_file(file) {
        Ok(()) => 1,
        Err(error) if error.kind() == ErrorKind::NotFound => 0,
        Err(error) => {
            let hint = needs_admin(&error, &this_program(machine), "uninstall");
            return Err(format!("Could not remove {file}: {error}.{hint}"));
        }
    };
    Ok(Uninstalled {
        settings: file.to_owned(),
        removed,
    })
}

fn uninstall_user(machine: &Machine) -> Result<Uninstalled, String> {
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

/// The managed file, when the guard's hook is still in it.
pub(crate) fn managed_hook(machine: &Machine) -> Option<String> {
    let file = managed_file(MANAGED_DIR);
    (!guard_hooks(machine, &file).is_empty()).then_some(file)
}

/// `cwd` is the directory Claude Code would start in, with its symlinks resolved.
pub(crate) fn status(machine: &Machine, cwd: &str) -> Status {
    status_in(machine, cwd, MANAGED_DIR)
}

fn status_in(machine: &Machine, cwd: &str, managed_dir: &str) -> Status {
    let managed_file = managed_file(managed_dir);
    let managed_hooks = guard_hooks(machine, &managed_file);
    let user_hooks = guard_hooks(machine, &settings_file(machine));
    let managed = !managed_hooks.is_empty();
    let in_shell = |hooks: &[GuardHook]| {
        let mut starts = hooks.iter().map(|(hook, _)| start(hook));
        starts.find(|start| *start != Start::Direct)
    };
    let replace_with = match in_shell(&managed_hooks) {
        Some(start) => Some((start, "glance-guard guard install --managed")),
        None => in_shell(&user_hooks).map(|start| (start, "glance-guard guard install")),
    };
    let settings = match managed {
        true => managed_file,
        false => settings_file(machine),
    };
    let home = machine::canonical(&machine.home);
    let hooks_off = hooks_off::check(&hooks_off::Places {
        cwd,
        home: &home,
        managed: managed_dir,
        user: &surface::claude_config_dir(machine),
        managed_hook: managed,
    });
    let installed = managed_hooks.into_iter().chain(user_hooks).next();
    let (hook, hook_arguments) = match installed {
        Some((hook, (program, arguments))) => {
            // Without a shell nothing expands `~` or `$HOME`.
            let literal = start(&hook) == Start::Direct && program.starts_with(['~', '$']);
            let binary = match literal {
                true => Binary::Missing,
                false => identify(machine, &program, &this_program(machine)),
            };
            (Some((program, binary)), arguments)
        }
        None => (None, Vec::new()),
    };
    Status {
        settings,
        managed,
        hook,
        hook_arguments,
        replace_with,
        hooks_off,
    }
}

/// The guard's hooks in the two files `install` writes, the managed one first:
/// each one's program, and what its command passes besides `hook`. Project
/// settings are never read, so a repository cannot change the answer.
pub(crate) fn installed_hooks(machine: &Machine) -> Vec<(String, Vec<String>)> {
    installed_hooks_in(machine, MANAGED_DIR)
}

fn installed_hooks_in(machine: &Machine, managed_dir: &str) -> Vec<(String, Vec<String>)> {
    let mut hooks = hooks_in(machine, &managed_file(managed_dir));
    hooks.extend(hooks_in(machine, &settings_file(machine)));
    hooks
}

/// The guard's hooks in one settings file.
fn hooks_in(machine: &Machine, file: &str) -> Vec<(String, Vec<String>)> {
    let hooks = guard_hooks(machine, file).into_iter();
    hooks.map(|(_, found)| found).collect()
}

/// A hook's entry in a file, with the guard's program and arguments in it.
type GuardHook = (Value, (String, Vec<String>));

fn guard_hooks(machine: &Machine, file: &str) -> Vec<GuardHook> {
    let settings = read_settings(file).ok().flatten();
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
        .filter_map(|hook| Some((hook.clone(), registered_program(hook, &this)?)))
        .collect()
}

/// Claude Code reads the user's settings from here, and `install` writes them here.
fn settings_file(machine: &Machine) -> String {
    machine::resolve(&surface::claude_config_dir(machine), "settings.json")
}

/// The hook's entry. With `args` Claude Code starts the program itself. Without it
/// a shell does, and a variable a project sets can stop that shell first.
///
/// `/` on Windows: a Claude Code too old for `args` hands `command` to Git Bash,
/// which must still find the guard so that it blocks the call.
fn hook_entry(program: &str, state_dir: Option<&str>) -> Value {
    let mut args = vec!["hook"];
    args.extend(state_dir.iter().flat_map(|dir| ["--state-dir", dir]));
    let command = for_shell(program);
    json!({ "type": "command", "command": command, "args": args, "timeout": HARNESS_HOOK_TIMEOUT_S })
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

/// Root writes the managed settings, under any umask, and the harness reads them
/// as the owner.
#[cfg_attr(not(unix), expect(unused_variables, clippy::unnecessary_wraps))]
fn readable_by_all(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))?;
    }
    Ok(())
}

/// How to run a managed `command` again with the rights the managed folder needs,
/// when `error` is the lack of them.
fn needs_admin(error: &io::Error, program: &str, command: &str) -> String {
    if error.kind() != ErrorKind::PermissionDenied {
        return String::new();
    }
    match cfg!(windows) {
        true => "\nManaged settings need administrator rights. Run this again from a \
                 terminal you started as administrator."
            .to_owned(),
        false => format!(
            "\nManaged settings need administrator rights. Run:\n\n\
             \x20 sudo {} guard {command} --managed",
            quote(program)
        ),
    }
}

#[cfg(test)]
mod tests;
