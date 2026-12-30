//! Judges one file a call writes or deletes: where it lands, and what is there.

use super::verdict::{self, Lands};
use crate::call::{Call, Verdict};
use crate::case::Case;
use crate::config::{Config, DirAction, DirClass};
use crate::machine::{self, Folder, Machine};
use crate::project::{Project, Secrets};
use crate::shell::{Dirs, Part, Script, Word};
use crate::surface::{
    self, IS_GIT_CONFIG, Risk, Surface, Surfaces, glob_surface, is_cwd_relative, is_hook_script,
    name_risk, with_inert_name,
};
use std::borrow::Cow;
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// Text to resolve in one call, with [`LOOKUP`] for each path, before the call asks.
const WORK: usize = 48 << 20;
const LOOKUP: usize = 640;

#[derive(Clone, Debug, Default)]
pub(super) struct Landing {
    pub(super) dirs: Vec<Rc<str>>,
    /// A `cd` to a directory the guard cannot name may be in effect.
    unknown: bool,
    /// The same for any `cd` of the line. It only stops the remedy from naming an exemption.
    pub(super) unresolved_cd: bool,
}

#[derive(Clone, Copy)]
pub(super) struct Target<'t> {
    pub(super) path: &'t str,
    pub(super) landing: &'t Landing,
    pub(super) channel: &'t str,
}

pub(super) struct Hit<'t> {
    pub(super) surface: Surface,
    path: Rc<str>,
    raw: &'t str,
    dirs: &'t [Rc<str>],
}

/// One directory, and by the path as written, where each path in it leads.
type RealPaths = (Folder, HashMap<String, Option<Rc<str>>>);

pub(super) struct Judge<'a> {
    pub(super) call: &'a Call,
    pub(super) project: &'a Project<'a>,
    config: &'a Config,
    surfaces: Surfaces<'a>,
    pub(super) cwd: Landing,
    resolved: RefCell<HashMap<Rc<str>, RealPaths>>,
    found: RefCell<HashMap<Rc<str>, Option<Surface>>>,
    work: Cell<usize>,
    /// Follows no `cd` that a reader did not tie to the target.
    stays: bool,
}

impl<'a> Judge<'a> {
    pub(super) fn new(case: &Case<'a>) -> Self {
        Self {
            call: case.call,
            project: case.project,
            config: case.config,
            surfaces: Surfaces::new(case.machine(), &case.call.cwd),
            cwd: Landing {
                dirs: vec![Rc::from(&*case.call.cwd)],
                ..Landing::default()
            },
            resolved: RefCell::default(),
            found: RefCell::default(),
            work: Cell::new(WORK),
            stays: false,
        }
    }

    /// For a call that spent the first judge. Only its denies count.
    pub(super) fn brief(case: &Case<'a>) -> Self {
        Self {
            work: Cell::new(WORK / 4),
            stays: true,
            ..Self::new(case)
        }
    }

    pub(super) fn machine(&self) -> &'a Machine {
        self.project.machine
    }

    pub(super) fn is_spent(&self) -> bool {
        self.work.get() == 0
    }

    pub(super) fn resolve(&self, raw: &str, dir: &Rc<str>) -> Option<Rc<str>> {
        let cost = raw.len() + dir.len();
        self.spend(cost)?;
        let mut resolved = self.resolved.borrow_mut();
        let (folder, in_dir) = match resolved.get_mut(dir) {
            Some(in_dir) => in_dir,
            None => resolved.entry(dir.clone()).or_insert_with(|| {
                let folder = machine::resolve(&self.machine().process_dir, dir);
                (Folder::new(folder), HashMap::new())
            }),
        };
        if let Some(path) = in_dir.get(raw) {
            return path.clone();
        }
        self.spend(LOOKUP)?;
        let path = surface::resolve_in(self.machine(), raw, dir, folder);
        let path = path.ok().map(Rc::from);
        in_dir.insert(raw.to_owned(), path.clone());
        path
    }

    fn spend(&self, cost: usize) -> Option<()> {
        let left = self.work.get().checked_sub(cost);
        self.work.set(left.unwrap_or(0));
        left.map(|_| ())
    }

    fn surface_at(&self, path: &Rc<str>) -> Option<Surface> {
        if self.is_excused(path) {
            return None;
        }
        if let Some(found) = self.found.borrow().get(path) {
            return *found;
        }
        let surface = self.surfaces.at(path);
        self.found.borrow_mut().insert(path.clone(), surface);
        surface
    }

    fn is_excused(&self, path: &str) -> bool {
        let excused = self.project.allowed_write_paths();
        excused.iter().any(|excused| excused == path)
    }

    fn places<'t>(&'t self, raw: &str, dirs: &'t [Rc<str>]) -> &'t [Rc<str>] {
        match is_cwd_relative(self.machine(), raw) {
            true => dirs,
            false => &self.cwd.dirs,
        }
    }

    /// `dirs`, and the directory bash's `cd` reads `E:x` from: both readings count.
    fn readings<'t>(&self, raw: &str, dirs: &'t [Rc<str>]) -> impl Iterator<Item = Rc<str>> + 't {
        let root = surface::cd_reading(self.machine(), raw).map(Rc::from);
        dirs.iter().cloned().chain(root)
    }

    pub(super) fn hit<'t>(&'t self, raw: &'t str, dirs: &'t [Rc<str>]) -> Option<Hit<'t>> {
        let dirs = self.places(raw, dirs);
        let mut hits = self.readings(raw, dirs).filter_map(|dir| {
            let path = self.resolve(raw, &dir)?;
            Some(Hit {
                surface: self.surface_at(&path)?,
                path,
                raw,
                dirs,
            })
        });
        // `.git` is in every directory, so it must not hide what the path is in another.
        let first = hits.next()?;
        match first.surface == Surface::GitConfig {
            true => Some(
                hits.find(|hit| hit.surface != Surface::GitConfig)
                    .unwrap_or(first),
            ),
            false => Some(first),
        }
    }

    pub(super) fn depth_of_guard(&self, raw: &str, dirs: &[Rc<str>]) -> Option<usize> {
        let depth = |dir| {
            let path = self.resolve(raw, &dir)?;
            let depth = self.surfaces.depth_of_guard(&path)?;
            (!self.is_excused(&path)).then_some(depth)
        };
        let dirs = self.places(raw, dirs);
        self.readings(raw, dirs).filter_map(depth).min()
    }

    pub(super) fn names_guard(&self, raw: &str) -> bool {
        self.unresolved(raw) == Some(Risk::GuardInstall)
    }

    pub(super) fn visited(&self, script: &Script) -> Landing {
        let mut landing = self.cwd.clone();
        if self.stays {
            landing.unresolved_cd = !script.cds.is_empty() || script.cd_unresolved;
            return landing;
        }
        let mut seen: HashSet<Rc<str>> = landing.dirs.iter().cloned().collect();
        let mut dir = landing.dirs[0].clone();
        for cd in &script.cds {
            let Some(next) = self.resolve(cd, &dir) else {
                landing.unresolved_cd = true;
                return landing;
            };
            dir = next;
            if seen.insert(dir.clone()) {
                landing.dirs.push(dir.clone());
            }
        }
        landing.unresolved_cd = script.cd_unresolved;
        landing
    }

    /// A directory the guard cannot name keeps the call's own, because the commonest
    /// one is `cd "$(git rev-parse --show-toplevel)"`.
    pub(super) fn landing<'t>(&self, dirs: &Dirs, visited: &'t Landing) -> Cow<'t, Landing> {
        if dirs.visited && dirs.known.is_empty() {
            return Cow::Borrowed(visited);
        }
        let cwd = &self.cwd.dirs[0];
        let mut landing = Landing::default();
        let mut seen = HashSet::new();
        for word in &dirs.known {
            let known = word.is_known();
            // Past a link a directory is unreadable, whatever its unknown part holds.
            let read = (known || cfg!(windows)).then(|| self.resolve(&word.render(), cwd));
            let dir = read.flatten().filter(|dir| known || surface::is_link(dir));
            landing.unknown |= dir.is_none() && !self.is_spent();
            let dir = dir.unwrap_or_else(|| cwd.clone());
            if seen.insert(dir.clone()) {
                landing.dirs.push(dir);
            }
        }
        if dirs.visited {
            landing.unresolved_cd = visited.unresolved_cd;
            let others = visited.dirs.iter().filter(|dir| !seen.contains(*dir));
            landing.dirs.extend(others.cloned());
        }
        Cow::Owned(landing)
    }

    /// `bulk`: the command does not name each file it puts there.
    pub(super) fn write(&self, target: Target, bulk: bool, quote: &Quote) -> Option<Verdict> {
        let Target {
            path,
            landing,
            channel,
        } = target;
        let beside_guard = || bulk && self.depth_of_guard(path, &landing.dirs) == Some(1);
        if let Some(hit) = self.hit(path, &landing.dirs) {
            if hit.surface == Surface::GuardInstall {
                return Some(verdict::program(path, channel, "write to"));
            }
            if hit.surface == Surface::GitConfig && beside_guard() {
                return Some(verdict::bulk_write(path, channel));
            }
            let unknown = landing.unknown || landing.unresolved_cd;
            return self.write_hit(&hit, channel, quote, unknown);
        }
        if self.names_guard(path) {
            return Some(verdict::unresolved(path, channel, "write to"));
        }
        if beside_guard() {
            return Some(verdict::bulk_write(path, channel));
        }
        self.unknown_dir(target, "writes")
    }

    pub(super) fn write_hit(
        &self,
        hit: &Hit,
        channel: &str,
        quote: &Quote,
        unknown_dir: bool,
    ) -> Option<Verdict> {
        if asks(hit.surface) {
            let named = self.named(hit, unknown_dir);
            return Some(verdict::surface_ask(hit.surface, &named, channel, "writes"));
        }
        let class = match hit.surface {
            Surface::AgentDir(class) => class,
            Surface::VsCodeSettings | Surface::CodexSettings => DirClass::Settings,
            _ => return Some(self.deny_write(hit, channel, unknown_dir)),
        };
        let judge_route = match self.config.d2_agent_dir.get(class) {
            DirAction::Allow => return None,
            DirAction::Deny => return Some(self.deny_write(hit, channel, unknown_dir)),
            DirAction::AskJudge => true,
            DirAction::AlwaysAsk => false,
        };
        let quote = quote.text(self.project.secrets(self.config));
        Some(verdict::class_ask(
            class,
            judge_route,
            &self.named(hit, unknown_dir),
            channel,
            quote,
        ))
    }

    fn deny_write(&self, hit: &Hit, channel: &str, unknown_dir: bool) -> Verdict {
        let unknown = unknown_dir && is_cwd_relative(self.machine(), hit.raw);
        let elsewhere = self.elsewhere(hit);
        let lands = if unknown {
            Lands::Unknown
        } else if elsewhere.is_empty() {
            Lands::At(&hit.path)
        } else {
            let paths = std::iter::once(&hit.path).chain(&elsewhere);
            Lands::OneOf(paths.map(|path| &**path).collect())
        };
        verdict::write(hit.surface, hit.raw, channel, lands)
    }

    /// Denies every class of agent file: the string is only a part of what the code
    /// writes, as in `'~/.claude/CLAUDE.md'.replace(…)`.
    pub(super) fn write_in_code(&self, hit: &Hit, channel: &str, unknown_dir: bool) -> Verdict {
        if asks(hit.surface) {
            let named = self.named(hit, unknown_dir);
            return verdict::surface_ask(hit.surface, &named, channel, "writes");
        }
        let lands = match self.lands_once(hit, unknown_dir) {
            true => Lands::At(&hit.path),
            false => Lands::InCode,
        };
        verdict::write(hit.surface, hit.raw, channel, lands)
    }

    /// Each real path the call may reach. A link, or a directory the guard cannot
    /// name, leaves only the path as written.
    fn named<'h>(&self, hit: &'h Hit, unknown_dir: bool) -> Cow<'h, str> {
        let unknown = unknown_dir && is_cwd_relative(self.machine(), hit.raw);
        if unknown || hit.surface == Surface::Link {
            return Cow::Borrowed(hit.raw);
        }
        let elsewhere = self.elsewhere(hit);
        let paths = std::iter::once(&hit.path).chain(&elsewhere);
        match elsewhere.is_empty() {
            true => Cow::Borrowed(&hit.path),
            false => Cow::Owned(paths.map(|path| &**path).collect::<Vec<_>>().join(" or ")),
        }
    }

    /// The write can land only at `hit.path`.
    fn lands_once(&self, hit: &Hit, unknown_dir: bool) -> bool {
        let unknown = unknown_dir && is_cwd_relative(self.machine(), hit.raw);
        !unknown && self.elsewhere(hit).is_empty()
    }

    fn elsewhere(&self, hit: &Hit) -> Vec<Rc<str>> {
        let mut seen = HashSet::from([hit.path.clone()]);
        let paths = hit.dirs.iter().filter_map(|dir| self.resolve(hit.raw, dir));
        paths.filter(|path| seen.insert(path.clone())).collect()
    }

    pub(super) fn delete(&self, target: Target) -> Option<Verdict> {
        let Target {
            path,
            landing,
            channel,
        } = target;
        if self.depth_of_guard(path, &landing.dirs).is_some() {
            return Some(verdict::program(path, channel, "delete"));
        }
        // Without its config a repository has no remotes, which adds no host.
        let hit = self.hit(path, &landing.dirs);
        let Some(hit) = hit.filter(|hit| hit.surface != Surface::GitConfig) else {
            if self.names_guard(path) {
                return Some(verdict::unresolved(path, channel, "delete"));
            }
            // Asks wherever it is, even where writing one is ordinary work.
            let dirs = &landing.dirs;
            let mut scripts = dirs.iter().filter_map(|dir| self.resolve(path, dir));
            if let Some(script) = scripts.find(|path| is_hook_script(path)) {
                let surface = Surface::HookScript;
                let hit = Hit {
                    surface,
                    path: script,
                    raw: path,
                    dirs,
                };
                let named = self.named(&hit, landing.unknown || landing.unresolved_cd);
                return Some(verdict::surface_ask(surface, &named, channel, "deletes"));
            }
            return self.unknown_dir(target, "deletes");
        };
        let named = self.named(&hit, landing.unknown || landing.unresolved_cd);
        Some(match hit.surface {
            surface if asks(surface) => verdict::surface_ask(surface, &named, channel, "deletes"),
            surface => verdict::delete(surface, path, channel),
        })
    }

    /// Only the target's name can say so, or `npm test > out.txt` would ask.
    fn unknown_dir(&self, target: Target, verb: &str) -> Option<Verdict> {
        let path = target.path;
        if !target.landing.unknown || !is_cwd_relative(self.machine(), path) {
            return None;
        }
        let risk = name_risk(path)?;
        // Without its config a repository has no remotes, which adds no host.
        if verb == "deletes" && risk == IS_GIT_CONFIG {
            return None;
        }
        Some(verdict::unknown_dir(&risk, path, target.channel, verb))
    }

    pub(super) fn pattern_risk(&self, word: &Word, landing: &Landing) -> Option<Risk> {
        let possible = |why: String| Some(Risk::Possible(why));
        if let Some(name) = glob_surface(word) {
            return possible(format!("a glob in the path can match {name}"));
        }
        if word.can_split() {
            return possible("an unquoted expansion can split into several file names".to_owned());
        }
        if !word
            .0
            .iter()
            .any(|part| matches!(part, Part::Unknown { .. }))
        {
            // Globs only: every match is a file that exists, and only one is the guard's.
            let guard = self.depth_of_guard(&word.render(), &landing.dirs) == Some(0);
            let what = Surface::GuardInstall.describe();
            return guard.then(|| Risk::Possible(format!("a glob in the path can match {what}")));
        }
        let named = with_inert_name(word);
        if let Some(named) = named.as_ref().filter(|word| word.is_known()) {
            let named = named.render();
            let what = self.hit(&named, &landing.dirs)?.surface.describe();
            return possible(format!("its file name is unknown, and it lands in {what}"));
        }
        self.surfaces
            .unresolved(&named.as_ref().unwrap_or(word).render())
    }

    pub(super) fn unresolved(&self, raw: &str) -> Option<Risk> {
        self.surfaces.unresolved(raw)
    }
}

fn asks(surface: Surface) -> bool {
    matches!(
        surface,
        Surface::GitHook
            | Surface::RootHooks
            | Surface::GitConfig
            | Surface::OutsideCwd
            | Surface::Link
    )
}

/// Cut once, because one long line can raise thousands of asks.
pub(super) struct Quote<'a> {
    text: Cow<'a, str>,
    cut: OnceCell<String>,
}

impl<'a> Quote<'a> {
    pub(super) fn new(text: impl Into<Cow<'a, str>>) -> Self {
        Self {
            text: text.into(),
            cut: OnceCell::new(),
        }
    }

    fn text(&self, secrets: &Secrets) -> &str {
        // Longer than any quote, so that the reason still decides where it ends.
        const ENOUGH: usize = 1_000;
        self.cut
            .get_or_init(|| crate::reason::excerpt(&secrets.hide_start(&self.text), ENOUGH))
    }
}

#[cfg(test)]
mod tests;
