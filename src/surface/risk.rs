//! Whether a path that cannot be resolved could still be a control surface.

use super::Surfaces;
use super::names::{
    self, CLAUDE_DIR, CURSOR_DIR, DEFINITION_DIRS, HOOKS_DIR, SCRIPTS, SKILL_DIR, SURFACE_DIRS,
    is_one_of, is_under, segments,
};
use super::resolve::{self, resolve};
use crate::machine;
use crate::text;

const UNDER_GIT_HOOKS: &str = "it is under a git hooks folder, a control surface";
const IN_AGENT_HOOKS: &str = "it is a hook script or a hooks config in an agent folder";
pub(crate) const IS_GIT_CONFIG: &str = "it is a repository's git config, which names its remotes";

/// Why a path that cannot be resolved could still be a control surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Risk {
    /// Its text names the guard's own program, which is certain enough to deny.
    GuardInstall,
    Possible(String),
}

impl Risk {
    pub(crate) fn describe(&self) -> &str {
        match self {
            Self::GuardInstall => {
                "its literal text names bin/glance-guard, the Glance guard's own program"
            }
            Self::Possible(why) => why,
        }
    }
}

/// Why a relative path is a control surface in whatever directory it lands.
///
/// For a path after a `cd` the guard cannot follow, when only the name is left.
/// Scripts do not count here, or `npm test > out.js` would ask.
pub(crate) fn name_risk(raw: &str) -> Option<String> {
    let path = text::trim(raw).replace('\\', "/");
    let (dir, base) = path.rsplit_once('/').unwrap_or(("", &path));
    if let Some((what, _)) = names::surface_file(base) {
        return Some(format!("{base} is {what}, wherever it lands"));
    }
    let folders: Vec<&str> = dir.split('/').filter(|name| !name.is_empty()).collect();
    if let Some(why) = under_surface_dir(&folders) {
        return Some(why);
    }
    if names::in_project_skills(&or_agent_folder(&folders)) {
        return Some(under_skills());
    }
    // Only as the first folder, where an agent reads it: `src/hooks/` is source.
    if let Some(first) = folders.first()
        && (is_one_of(first, &DEFINITION_DIRS) || is_one_of(first, &[HOOKS_DIR]))
    {
        return Some(format!(
            "it is under {first}/, which the agent loads as behaviour"
        ));
    }
    // `a//b` is `a/b`.
    let names: Vec<&str> = path.split('/').filter(|name| !name.is_empty()).collect();
    if names::is_git_config(&names) {
        return Some(IS_GIT_CONFIG.to_owned());
    }
    names::under_git_hooks(&names).then(|| UNDER_GIT_HOOKS.to_owned())
}

impl Surfaces<'_> {
    /// Why `raw`, which [`resolve`] refused, could still be a control surface.
    ///
    /// An unknown folder alone is no reason: if `$DIR/notes.md` asked as
    /// `$DIR/.mcp.json` does, owners would learn to approve without reading.
    pub(crate) fn unresolved(&self, raw: &str) -> Option<Risk> {
        let expanded = resolve::expand(self.machine, raw);
        let expansion = resolve::unresolved(&expanded)?;
        let path = expanded.replace('\\', "/");
        let names: Vec<&str> = path.split('/').filter(|name| !name.is_empty()).collect();
        if names::end_in_guard_program(&names) {
            return Some(Risk::GuardInstall);
        }
        self.possible(&path, expansion).map(Risk::Possible)
    }

    fn possible(&self, path: &str, expansion: &str) -> Option<String> {
        let (dir, base) = path.rsplit_once('/').unwrap_or(("", path));
        if is_open(base) {
            return Some(format!(
                "the file name itself contains an unresolved expansion (\"{expansion}\")"
            ));
        }
        if let Some((what, _)) = names::surface_file(base) {
            return Some(format!(
                "{base} is {what}, whatever directory it resolves to"
            ));
        }
        if names::has_extension(base, &SCRIPTS) {
            return Some(format!("it writes an executable script (\"{base}\")"));
        }
        // `a//b` is `a/b`.
        let names: Vec<&str> = dir.split('/').filter(|name| !name.is_empty()).collect();
        if let Some(why) = under_surface_dir(&names) {
            return Some(why);
        }
        if names::under_git_hooks(&names) {
            return Some(UNDER_GIT_HOOKS.to_owned());
        }
        if names::is_git_config(&[&names[..], &[base]].concat()) {
            return Some(IS_GIT_CONFIG.to_owned());
        }
        // `$X/skills/` does not count, because `$X` may be `src`. `skills/$X/` does.
        let folders = or_agent_folder(&names);
        let in_skills = match names::is_absolute(path) {
            true => names::in_agent_folder_skills(&folders),
            false => names::in_project_skills(&folders),
        };
        if in_skills {
            return Some(under_skills());
        }
        if in_agent_hooks(&folders, base) {
            return Some(IN_AGENT_HOOKS.to_owned());
        }
        self.opens_in_agent_home(path, dir)
            .then(|| "it is under the guard's or the agent's home config directory".to_owned())
    }

    /// Is the part of `dir` before its first unknown name in the guard's or an agent's folder?
    fn opens_in_agent_home(&self, path: &str, dir: &str) -> bool {
        let known: Vec<&str> = dir.split('/').take_while(|name| !is_open(name)).collect();
        let prefix = match known.join("/") {
            known if !known.is_empty() => known,
            _ if names::is_absolute(path) => "/".to_owned(),
            _ => ".".to_owned(),
        };
        // As written too: a link inside such a folder must not lead the path out of it.
        let written = machine::resolve(&self.real_cwd, &prefix);
        let real = resolve(self.machine, &prefix, self.cwd).ok();
        let home = &self.machine.home;
        let folders = [
            &self.machine.glance_home,
            &machine::resolve(home, CURSOR_DIR),
            &machine::resolve(home, CLAUDE_DIR),
            &self.cursor,
            &self.claude,
        ];
        [Some(written), real].iter().flatten().any(|path| {
            let path = segments(path);
            folders.iter().any(|folder| is_under(&path, folder))
        })
    }
}

/// Does this name hold an expansion, such as `$X`, `$(…)`, `$3` or a backtick?
fn is_open(name: &str) -> bool {
    name.contains(['$', '`'])
}

/// The folders, with an agent folder for each unknown name that opens with `.`:
/// `.$X` may be `.agents`.
fn or_agent_folder<'a>(folders: &[&'a str]) -> Vec<&'a str> {
    let may_be = |name: &str| name.starts_with('.') && is_open(name);
    let known = folders.iter().map(|&name| match may_be(name) {
        true => CLAUDE_DIR,
        false => name,
    });
    known.collect()
}

/// Is this a file under an agent folder's `hooks/`, or a `hooks.json` directly in one?
fn in_agent_hooks(folders: &[&str], base: &str) -> bool {
    let is_agents = |dir: &&str| names::is_agent_folder(dir);
    let config = names::same(base, "hooks.json") && folders.last().is_some_and(is_agents);
    let mut pairs = folders.windows(2);
    let script = pairs.any(|pair| names::same(pair[1], HOOKS_DIR) && is_agents(&pair[0]));
    config || (script && !names::has_extension(base, &["md"]))
}

fn under_surface_dir(names: &[&str]) -> Option<String> {
    let dir = names.iter().find(|name| is_one_of(name, &SURFACE_DIRS))?;
    Some(format!("it is under {dir}/, a control surface"))
}

fn under_skills() -> String {
    format!("it is under {SKILL_DIR}/, which the agent loads as a skill")
}

#[cfg(test)]
mod tests;
