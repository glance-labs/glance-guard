//! `glance-guard hook`: reads one payload, answers it, and never crashes the host.
//!
//! Claude Code starts it before every tool call and waits for it. Whatever goes
//! wrong here ends in silence and exit 0, which leaves the call to the host's own
//! permission flow (ADR-0001, ADR-0002).

use crate::adapter;
use crate::call::{Decision, Source};
use crate::case::Case;
use crate::config::Config;
use crate::core;
use crate::machine::Machine;
use crate::network::{Network, Online};
use crate::project::Project;
use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

/// The shell reader needs this much (ADR-0026). A stack overflow cannot be caught.
const STACK: usize = 16 << 20;

/// `state_dir` is the owner's `--state-dir`, from the hook's command.
pub(crate) fn run(state_dir: Option<String>) -> ExitCode {
    core::silence_panics();
    let limit = time_limit(std::env::var("GLANCE_HOOK_TIMEOUT_MS").ok().as_deref());
    let (done, answered) = mpsc::channel();
    // On its own thread, so that the limit also holds while it reads stdin or is busy.
    // Returning from here ends it.
    let guard = thread::Builder::new().stack_size(STACK);
    let guard = guard.spawn(move || done.send(answer(state_dir.as_deref())));
    if guard.is_ok()
        && let Ok(Some(answer)) = answered.recv_timeout(limit)
    {
        // `print!` would panic when the host has closed the pipe.
        let mut stdout = io::stdout();
        let _ = stdout.write_all(answer.as_bytes());
        let _ = stdout.flush();
    }
    ExitCode::SUCCESS
}

/// How long the whole hook may take. Anything that is not a positive number is the
/// default, so that a typo cannot switch the guard off.
fn time_limit(setting: Option<&str>) -> Duration {
    let setting = setting.and_then(|text| text.trim().parse::<f64>().ok());
    let ms = setting.filter(|ms| ms.is_finite() && *ms >= 1.0);
    Duration::from_millis(ms.map_or(8000, |ms| ms as u64))
}

/// What to print for the payload on stdin, after the logs are written.
fn answer(state_dir: Option<&str>) -> Option<String> {
    let mut payload = Vec::new();
    io::stdin().read_to_end(&mut payload).ok()?;
    let machine = Machine::read(state_dir);
    let config = Config::load(&machine);
    respond(payload, &machine, &config, &Online::new(&machine, &config))
}

fn respond(
    payload: Vec<u8>,
    machine: &Machine,
    config: &Config,
    network: &dyn Network,
) -> Option<String> {
    let call = adapter::call(&payload, config)?;
    drop(payload);
    let project = Project::new(machine, &call.cwd);
    let case = Case::new(&call, config, &project);
    let started = Instant::now();
    let verdict = core::evaluate(&case, network);
    let elapsed_ms = Some(started.elapsed().as_millis() as u64);

    // The near-miss log leaves out most allows, so the trace is the only record of those.
    if config.trace || machine.var("GLANCE_TRACE") == Some("1") {
        let sends = core::sends_to_trace(&case, &verdict);
        project.log_trace(&call, &verdict, elapsed_ms, &sends);
    }
    // FR-9. A judge that was skipped ruled on nothing.
    let judged = verdict.source == Source::Judge && !verdict.detail.contains_key("skipped");
    if verdict.decision != Decision::Allow || judged {
        project.log_near_miss(&call, &verdict, elapsed_ms, project.secrets(config));
    }
    adapter::answer(&verdict)
}

#[cfg(test)]
mod tests;
