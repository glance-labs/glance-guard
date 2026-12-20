//! The guard's only two outbound calls: a package registry and the judge's model (FR-18).
//!
//! D5 and the judge get this, and nothing else does. Every outage is an
//! answer, so no caller has an error path that could become an allow.

mod http;
mod model;
mod registry;

use crate::config::Config;
use crate::machine::{self, Machine};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Registry {
    Npm,
    Pypi,
}

impl Registry {
    pub(crate) fn host(self) -> &'static str {
        match self {
            Self::Npm => registry::NPM,
            Self::Pypi => registry::PYPI,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct Package {
    pub(crate) registry: Registry,
    pub(crate) name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Lookup {
    Absent,
    /// `first_publish` is in milliseconds since 1970, and missing when the registry gives no date.
    Present {
        first_publish: Option<i64>,
    },
    /// The registry did not answer usefully, and why.
    Unavailable(String),
    /// The time for all of a call's lookups ran out first.
    Late,
}

/// What the judge asks the model.
pub(crate) struct Prompt<'a> {
    pub(crate) system: &'a str,
    pub(crate) user: &'a str,
}

pub(crate) trait Network {
    /// One answer per package, in the same order. A lookup still waiting at `until` is late.
    fn registry(&self, packages: &[Package], until: Instant) -> Vec<Lookup>;

    /// The model's reply, or why there is none.
    fn model(&self, prompt: &Prompt) -> Result<String, String>;
}

/// The owner's Anthropic key, from `AI_API_KEY` or else `ANTHROPIC_API_KEY`.
pub(crate) fn model_key(machine: &Machine) -> Option<&str> {
    let fallback = || machine.var("ANTHROPIC_API_KEY");
    machine.var("AI_API_KEY").or_else(fallback)
}

/// The first key variable that is present but empty.
pub(crate) fn empty_key(machine: &Machine) -> Option<&'static str> {
    let empty = |name: &&str| {
        machine
            .env
            .iter()
            .any(|(key, value)| key == name && value.is_empty())
    };
    ["AI_API_KEY", "ANTHROPIC_API_KEY"].into_iter().find(empty)
}

/// The real network.
pub(crate) struct Online<'a> {
    machine: &'a Machine,
    config: &'a Config,
    /// Where each registry is. Only a test points these elsewhere.
    registries: registry::Origins,
    trust: http::Trust,
}

impl<'a> Online<'a> {
    pub(crate) fn new(machine: &'a Machine, config: &'a Config) -> Self {
        Self {
            machine,
            config,
            registries: registry::Origins::default(),
            trust: http::Trust::default(),
        }
    }
}

impl Network for Online<'_> {
    fn registry(&self, packages: &[Package], until: Instant) -> Vec<Lookup> {
        registry::look_up(packages, until, self)
    }

    fn model(&self, prompt: &Prompt) -> Result<String, String> {
        let key = model_key(self.machine).ok_or("no model key configured")?;
        let request = model::Request::new(&self.config.judge, key, prompt)?;
        let trust = self.trust.clone();
        let budget = Duration::from_millis(self.config.judge.timeout_ms);
        let limit = machine::left(self.machine.until(budget));
        within(limit, move || request.send(trust))?
    }
}

/// What `work` returns, if it is done within `limit`. With no time at all it does
/// not start.
///
/// It runs on a thread that is left behind when time runs out, because nothing
/// can interrupt a name lookup. The process ends soon after.
fn within<T: Send + 'static>(
    limit: Duration,
    work: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    const TIMEOUT: &str = "The operation was aborted due to timeout";
    if limit.is_zero() {
        return Err(TIMEOUT.to_owned());
    }
    let (done, answer) = mpsc::channel();
    thread::Builder::new()
        .spawn(move || done.send(work()))
        .map_err(|error| error.to_string())?;
    answer.recv_timeout(limit).map_err(|error| {
        let why = match error {
            RecvTimeoutError::Timeout => TIMEOUT,
            RecvTimeoutError::Disconnected => "the request stopped unexpectedly",
        };
        why.to_owned()
    })
}

#[cfg(test)]
mod tests;
