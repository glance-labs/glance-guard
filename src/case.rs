//! One call with everything the guard knows about it, which is what a detector takes.
//!
//! Facts that more than one detector needs are worked out here once. It decides
//! nothing.

use crate::call::Call;
use crate::config::Config;
use crate::machine::Machine;
use crate::outbound::{self, Channel};
use crate::project::Project;
use crate::surface;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

/// Where each path points, or why that cannot be known, by directory and then by the path as written.
type Resolved = HashMap<String, HashMap<String, Result<Rc<str>, Rc<str>>>>;

pub(crate) struct Case<'a> {
    pub(crate) call: &'a Call,
    pub(crate) config: &'a Config,
    pub(crate) project: &'a Project<'a>,
    channels: OnceCell<Vec<Channel>>,
    resolved: RefCell<Resolved>,
}

impl<'a> Case<'a> {
    pub(crate) fn new(call: &'a Call, config: &'a Config, project: &'a Project<'a>) -> Self {
        Self {
            call,
            config,
            project,
            channels: OnceCell::new(),
            resolved: RefCell::default(),
        }
    }

    pub(crate) fn machine(&self) -> &'a Machine {
        self.project.machine
    }

    /// Each way this call can send data off the machine. Empty means it has none.
    pub(crate) fn channels(&self) -> &[Channel] {
        self.channels.get_or_init(|| outbound::channels(self.call))
    }

    /// Where `raw` points in `dir`, as [`surface::resolve`] says, worked out once
    /// per path: D2 and the check for a write outside the project ask about the same one.
    pub(crate) fn resolve(&self, raw: &str, dir: &str) -> Result<Rc<str>, Rc<str>> {
        let mut resolved = self.resolved.borrow_mut();
        let in_dir = match resolved.get_mut(dir) {
            Some(in_dir) => in_dir,
            None => resolved.entry(dir.to_owned()).or_default(),
        };
        if let Some(found) = in_dir.get(raw) {
            return found.clone();
        }
        let found = surface::resolve(self.machine(), raw, dir);
        let found = found.map(Rc::from).map_err(Rc::from);
        in_dir.insert(raw.to_owned(), found.clone());
        found
    }

    /// Whether [`Self::resolve`] already knows where `raw` points in `dir`.
    pub(crate) fn has_resolved(&self, raw: &str, dir: &str) -> bool {
        let resolved = self.resolved.borrow();
        resolved
            .get(dir)
            .is_some_and(|in_dir| in_dir.contains_key(raw))
    }

    /// Every host it sends to, each once.
    pub(crate) fn hosts(&self) -> Vec<String> {
        let hosts = self.channels().iter().flat_map(|channel| &channel.hosts);
        outbound::unique(hosts.cloned())
    }
}

#[cfg(all(test, unix))]
mod tests;
