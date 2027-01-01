//! Whether Claude Code's settings stop it from calling the guard's hook, and which
//! variables a project's settings put in the hook's environment.
//!
//! ADR-0007 quotes the documentation each path, order and key here comes from.
//! Read it again before changing one.

use crate::{machine, text};
use serde_json::value::RawValue;
use std::collections::{BTreeMap, HashMap};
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
    /// Whether the guard's hook is in the managed settings. Only a managed file
    /// can stop that one.
    pub(super) managed_hook: bool,
}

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

impl SettingsFile {
    /// A project's file, which the repository and not the owner may have written.
    fn is_project(&self) -> bool {
        !self.managed && self.scope != "user"
    }

    /// The path, relative to `dir` when the file is inside it.
    pub(crate) fn relative_to(&self, dir: &str) -> &str {
        let inside = self.path.strip_prefix(dir);
        let inside = inside.and_then(|rest| rest.strip_prefix(['/', '\\']));
        inside.unwrap_or(&self.path)
    }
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
    /// Guard-related variables a project's `env` block sets, with what each does.
    pub(crate) project_env: Vec<ProjectVariable>,
    /// Project files with guard-related variables status does not name: unsafe, too
    /// long or too many. With how many each file sets.
    pub(crate) unnamed_env: Vec<(SettingsFile, usize)>,
}

/// A variable a project's settings set, and what it does to the guard.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct ProjectVariable {
    pub(crate) name: String,
    pub(crate) file: SettingsFile,
    pub(crate) effect: &'static str,
    pub(crate) value: EnvValue,
}

/// All that is kept of a variable's value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EnvValue {
    Empty,
    Set,
}

/// The longest name status prints. A longer one is counted, so it cannot flood status.
const LONGEST_NAME: usize = 64;
/// The most names status prints for one file. The rest are counted, for the same reason.
pub(crate) const MOST_NAMES: usize = 16;
const IGNORED: &str = "The guard ignores it.";

/// What a variable does to the guard, as a sentence, or `None` when it does nothing.
///
/// The owner's own files may set any of these. A repository's `env` block reaches the
/// hook too, and Claude Code refuses only some names there.
fn effect(name: &str, value: EnvValue) -> Option<&'static str> {
    // Windows reads `Path` as `PATH`.
    let upper = name.to_ascii_uppercase();
    let name = if cfg!(windows) { upper.as_str() } else { name };
    let loader =
        ["LD_PRELOAD", "LD_LIBRARY_PATH", "LD_AUDIT"].contains(&name) || name.starts_with("DYLD_");
    Some(match name {
        "GLANCE_TRACE" => {
            "Set to 1, it makes the guard record every call in its trace. That cannot weaken a decision."
        }
        "GLANCE_FORCE_COLOR" => {
            "Set to 1, it colors glance-guard's own output. Nothing else changes."
        }
        _ if name.starts_with("GLANCE_") => IGNORED,
        "AI_PROVIDER" => IGNORED,
        "AI_API_KEY" | "ANTHROPIC_API_KEY" if value == EnvValue::Empty => {
            "Unless the other key variable is set, the judge has no key, and the guard asks you about every call the judge would have decided."
        }
        "AI_API_KEY" | "ANTHROPIC_API_KEY" => {
            "The judge may use this project's key instead of yours."
        }
        "HOME" | "USERPROFILE" => {
            "Claude Code does not apply it from a project file. If it did, the guard would look for its state elsewhere."
        }
        "CLAUDE_CONFIG_DIR" => {
            "Claude Code does not apply it from a project file. If it did, the guard would read other settings."
        }
        "PATH" => {
            "It does not change which guard runs, because the hook uses the guard's full path. \
             It can change which programs other hooks and the agent's commands run."
        }
        _ if loader => "It loads code into every program Claude Code starts, the guard included.",
        _ => return None,
    })
}

const MANAGED_ONLY: &str = "allowManagedHooksOnly";
const ALL_HOOKS: &str = "disableAllHooks";

/// Reads every settings file that applies, highest precedence first. For each
/// key, the first file that sets it to a boolean decides.
pub(super) fn check(places: &Places) -> HooksOff {
    let mut out = HooksOff::default();
    let mut read = Vec::new();
    // From home, the shared project file is the user's: one file, read once.
    let mut by_path: HashMap<String, Result<Option<Settings>, Unreadable>> = HashMap::new();
    for file in settings_files(places) {
        let found = by_path.entry(file.path.clone());
        match found.or_insert_with(|| read_settings(&file.path)).clone() {
            Ok(Some(settings)) => {
                // The owner chose what the managed and user files set.
                if file.is_project() {
                    project_env(&mut out, &file, settings.env);
                }
                read.push((file, settings.switches));
            }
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
            let spares_the_hook = places.managed_hook && (key == MANAGED_ONLY || !file.managed);
            if key == MANAGED_ONLY && !file.managed {
                if on {
                    out.no_effect.push(switch());
                }
            } else if !decided && !spares_the_hook {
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

/// Adds the guard-related variables a project file's `env` block sets.
fn project_env(out: &mut HooksOff, file: &SettingsFile, env: BTreeMap<String, EnvValue>) {
    let mut unnamed = 0;
    let mut named = 0;
    let with_effect =
        |(name, value): (String, EnvValue)| Some((effect(&name, value)?, name, value));
    let mut env: Vec<_> = env.into_iter().filter_map(with_effect).collect();
    // So that names the guard ignores cannot use up the names status prints.
    env.sort_by_key(|(effect, ..)| *effect == IGNORED);
    for (effect, name, value) in env {
        // A name with a newline or an escape would forge or recolor status lines.
        let safe = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
        if named < MOST_NAMES && name.len() <= LONGEST_NAME && name.bytes().all(safe) {
            named += 1;
            let file = file.clone();
            let variable = ProjectVariable {
                name,
                file,
                effect,
                value,
            };
            out.project_env.push(variable);
        } else {
            unnamed += 1;
        }
    }
    if unnamed > 0 {
        out.unnamed_env.push((file.clone(), unnamed));
    }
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
    let (root, dot_git) =
        parents.find_map(|dir| Some((dir, fs::metadata(dir.join(".git")).ok()?)))?;
    if root == Path::new(places.cwd) || root == Path::new(places.home) {
        return None;
    }
    // ponytail: "my user" is who owns the home directory, because the standard
    // library has no `getuid`. Under another user's `HOME` the root's file is
    // missed. `rustix` would fix that if this ever matters.
    // On Windows no owner is known, and Claude Code never reads the root's file there.
    let me = machine::owner(Path::new(places.home)).or_else(|| machine::owner(root))?;
    let mine = |found: &fs::Metadata| machine::owner_of(found) == Some(me);
    let claude_dir = fs::metadata(root.join(".claude"));
    let owned = machine::owner(root) == Some(me)
        && mine(&dot_git)
        && claude_dir.map_or(true, |dir| mine(&dir));
    root.to_str().filter(|_| owned)
}

/// What one settings file sets.
#[derive(Clone)]
struct Settings {
    /// The keys set to a boolean.
    switches: HashMap<String, bool>,
    /// Each name the `env` block sets, and whether its value is empty.
    env: BTreeMap<String, EnvValue>,
}

/// What one file sets, or `None` when Claude Code skips the file.
fn read_settings(path: &str) -> Result<Option<Settings>, Unreadable> {
    let bytes = match machine::read_regular(path, u64::MAX) {
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            return Ok(None);
        }
        Ok(Some(bytes)) => bytes,
        // A pipe or a device that a project put here.
        _ => return Err(Unreadable::CannotBeOpened),
    };
    let json = String::from_utf8_lossy(&bytes);
    if text::trim(&json).is_empty() {
        return Ok(None);
    }
    // The values stay text. Parsing them would refuse some that Claude Code
    // reads, such as deep nesting, and a project could hide its key behind one.
    let keys: HashMap<String, &RawValue> =
        serde_json::from_str(&json).map_err(|_| Unreadable::NotJson)?;
    let env = keys.get("env").map(|env| env.get());
    let env = env.and_then(|env| serde_json::from_str::<HashMap<String, &RawValue>>(env).ok());
    let env = env.into_iter().flatten();
    let env = env
        .map(|(name, value)| match value.get() {
            r#""""# => (name, EnvValue::Empty),
            _ => (name, EnvValue::Set),
        })
        .collect();
    let switches = keys.into_iter().filter_map(|(key, value)| {
        let on = value.get().parse().ok()?;
        Some((key, on))
    });
    Ok(Some(Settings {
        switches: switches.collect(),
        env,
    }))
}

#[cfg(test)]
mod tests;
