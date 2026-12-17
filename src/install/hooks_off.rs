//! Whether Claude Code's settings stop it from calling the guard's hook.
//!
//! ADR-0007 quotes the documentation each path, order and key here comes from.
//! Read it again before changing one.

use crate::{machine, text};
use serde_json::value::RawValue;
use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;

/// Where Claude Code looks, each as an absolute path with its symlinks resolved.
pub(super) struct Places<'a> {
    /// The directory Claude Code starts in.
    pub(super) cwd: &'a str,
    pub(super) home: &'a str,
    /// The folder of the settings an organization deploys.
    pub(super) managed: &'a str,
    /// The folder of the user's own settings.
    pub(super) user: &'a str,
}

/// Where managed settings are on this system.
pub(super) const MANAGED_DIR: &str = if cfg!(target_os = "macos") {
    "/Library/Application Support/ClaudeCode"
} else if cfg!(windows) {
    r"C:\Program Files\ClaudeCode"
} else {
    "/etc/claude-code"
};

/// Where Claude Code also takes settings from, which this check cannot read.
pub(crate) const NOT_CHECKED: &str = "--settings on the claude command line, server-managed settings, an MDM profile or registry policy";

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SettingsFile {
    /// The level, as Claude Code names it.
    pub(crate) scope: &'static str,
    pub(crate) path: String,
    /// Neither the user nor a repository can change a managed file.
    managed: bool,
}

/// A key set to `true`, and the file that sets it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Switch {
    pub(crate) key: &'static str,
    pub(crate) file: SettingsFile,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Unreadable {
    CannotBeOpened,
    NotJson,
}

#[derive(Debug, Default, PartialEq)]
pub(crate) struct HooksOff {
    /// What stops the hook, if anything does.
    pub(crate) stopped_by: Option<Switch>,
    /// The command that starts Claude Code with the hook on, when one can.
    pub(crate) start_command: Option<&'static str>,
    /// Keys in a file where Claude Code ignores them.
    pub(crate) no_effect: Vec<Switch>,
    pub(crate) unreadable: Vec<(SettingsFile, Unreadable)>,
}

const MANAGED_ONLY: &str = "allowManagedHooksOnly";
const ALL_HOOKS: &str = "disableAllHooks";

/// Reads every settings file that applies, highest precedence first. For each
/// key, the first file that sets it to a boolean decides.
pub(super) fn check(places: &Places) -> HooksOff {
    let mut out = HooksOff::default();
    let mut read = Vec::new();
    for file in settings_files(places) {
        match switches(&file.path) {
            Ok(Some(set)) => read.push((file, set)),
            Ok(None) => {}
            Err(why) => out.unreadable.push((file, why)),
        }
    }
    let mut user_stops_hooks = false;
    // `MANAGED_ONLY` first, so that it is the one named when both apply: no
    // command can override it.
    for key in [MANAGED_ONLY, ALL_HOOKS] {
        let mut decided = false;
        for (file, set) in &read {
            let Some(&on) = set.get(key) else { continue };
            let switch = || Switch {
                key,
                file: file.clone(),
            };
            user_stops_hooks |= on && key == ALL_HOOKS && file.scope == "user";
            if key == MANAGED_ONLY && !file.managed {
                if on {
                    out.no_effect.push(switch());
                }
            } else if !decided {
                decided = true;
                if on && out.stopped_by.is_none() {
                    out.stopped_by = Some(switch());
                }
            }
        }
    }
    if out.stopped_by.as_ref().is_some_and(|by| !by.file.managed) {
        out.start_command = Some(match user_stops_hooks {
            // Turns on the project's hooks too, but skipping its files would not help.
            true => r#"claude --settings '{"disableAllHooks":false}'"#,
            // The hook is in the user's file, which still loads.
            false => "claude --setting-sources user",
        });
    }
    out
}

fn settings_files(places: &Places) -> Vec<SettingsFile> {
    let file = |scope, dir: &str, name| SettingsFile {
        scope,
        path: machine::resolve(dir, name),
        managed: scope == "managed",
    };
    let drop_in_dir = machine::resolve(places.managed, "managed-settings.d");
    let drop_ins = fs::read_dir(&drop_in_dir).into_iter().flatten();
    let mut drop_ins: Vec<String> = drop_ins
        .filter_map(|entry| Some(entry.ok()?.file_name().to_string_lossy().into_owned()))
        .filter(|name| name.ends_with(".json"))
        .collect();
    // Claude Code merges them in this order, so the last one wins.
    drop_ins.sort_unstable();

    let mut files: Vec<SettingsFile> = drop_ins
        .iter()
        .rev()
        .map(|name| file("managed", &drop_in_dir, name))
        .collect();
    files.push(file("managed", places.managed, "managed-settings.json"));
    let local = ".claude/settings.local.json";
    match local_root(places) {
        Some(root) => {
            files.push(file("project local", root, local));
            files.push(file("project local, older location", places.cwd, local));
        }
        None => files.push(file("project local", places.cwd, local)),
    }
    files.push(file("shared project", places.cwd, ".claude/settings.json"));
    files.push(file("user", places.user, "settings.json"));
    files
}

/// The repository root, when Claude Code reads the local file there as well.
fn local_root<'a>(places: &Places<'a>) -> Option<&'a str> {
    let mut parents = Path::new(places.cwd).ancestors();
    let root = parents.find(|dir| dir.join(".git").exists())?;
    if root == Path::new(places.cwd) || root == Path::new(places.home) {
        return None;
    }
    // ponytail: "my user" is who owns the home directory, because the standard
    // library has no `getuid`. Under another user's `HOME` the root's file is
    // missed. `rustix` would fix that if this ever matters.
    let me = owner(Path::new(places.home)).or_else(|| owner(root))?;
    let mine = |path: &Path| owner(path) == Some(me);
    let claude_dir = root.join(".claude");
    let owned =
        mine(root) && mine(&root.join(".git")) && (!claude_dir.exists() || mine(&claude_dir));
    root.to_str().filter(|_| owned)
}

#[cfg(unix)]
fn owner(path: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt;
    fs::metadata(path).ok().map(|found| found.uid())
}

/// On Windows Claude Code never reads the root's local file.
#[cfg(windows)]
fn owner(_path: &Path) -> Option<u32> {
    None
}

/// The keys one file sets to a boolean, or `None` when Claude Code skips the file.
fn switches(path: &str) -> Result<Option<HashMap<String, bool>>, Unreadable> {
    match fs::metadata(path) {
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None);
        }
        // Reading a pipe that a project put here would never end.
        Ok(found) if found.is_file() => {}
        _ => return Err(Unreadable::CannotBeOpened),
    }
    let bytes = fs::read(path).map_err(|_| Unreadable::CannotBeOpened)?;
    let json = String::from_utf8_lossy(&bytes);
    if text::trim(&json).is_empty() {
        return Ok(None);
    }
    // The values stay text. Parsing them would refuse some that Claude Code
    // reads, such as deep nesting, and a project could hide its key behind one.
    let keys: HashMap<String, &RawValue> =
        serde_json::from_str(&json).map_err(|_| Unreadable::NotJson)?;
    let set = keys.into_iter().filter_map(|(key, value)| {
        let on = value.get().parse().ok()?;
        Some((key, on))
    });
    Ok(Some(set.collect()))
}

#[cfg(test)]
mod tests;
