//! One call with everything the guard knows about it, which is what a detector takes.
//!
//! Facts that more than one detector needs are worked out here once. It decides
//! nothing.

use crate::call::Call;
use crate::config::Config;
use crate::machine::Machine;
use crate::outbound::{self, Channel};
use crate::project::Project;
use std::cell::OnceCell;

pub(crate) struct Case<'a> {
    pub(crate) call: &'a Call,
    pub(crate) config: &'a Config,
    pub(crate) project: &'a Project<'a>,
    channels: OnceCell<Vec<Channel>>,
}

impl<'a> Case<'a> {
    pub(crate) fn new(call: &'a Call, config: &'a Config, project: &'a Project<'a>) -> Self {
        Self {
            call,
            config,
            project,
            channels: OnceCell::new(),
        }
    }

    pub(crate) fn machine(&self) -> &'a Machine {
        self.project.machine
    }

    /// Each way this call can send data off the machine. Empty means it has none.
    pub(crate) fn channels(&self) -> &[Channel] {
        self.channels.get_or_init(|| outbound::channels(self.call))
    }

    /// Every host it sends to, each once.
    pub(crate) fn hosts(&self) -> Vec<String> {
        let hosts = self.channels().iter().flat_map(|channel| &channel.hosts);
        outbound::unique(hosts.cloned())
    }
}
