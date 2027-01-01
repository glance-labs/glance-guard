//! `glance-guard hook`: reads one payload, answers it, and never crashes the harness.
//!
//! The harness starts it before every tool call and waits for it. Whatever
//! goes wrong here ends in silence and exit 0, which leaves the call to the
//! harness's own permission flow (ADR-0001, ADR-0002).

use crate::call::{Decision, Source};
use crate::case::Case;
use crate::config::{ANSWER_RESERVE_MS, Config};
use crate::core;
use crate::harness;
use crate::machine::{self, Machine};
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
    let started = Instant::now();
    // The limit is in the config, so the clock starts before reading it. Both read
    // only local files. The harness's own timeout still holds if one hangs.
    let read = || {
        let mut machine = Machine::read(state_dir.as_deref());
        let config = Config::load(&machine);
        let wait_ms = config.hook_timeout_ms.saturating_sub(ANSWER_RESERVE_MS);
        machine.answer_by = Some(started + Duration::from_millis(wait_ms));
        (machine, config)
    };
    let Ok((machine, config)) = std::panic::catch_unwind(read) else {
        return ExitCode::SUCCESS;
    };
    let deadline = started + Duration::from_millis(config.hook_timeout_ms);
    let (done, answered) = mpsc::channel();
    // On its own thread, so that the limit also holds while it reads stdin or is busy.
    // Returning from here ends it.
    let guard = thread::Builder::new().stack_size(STACK);
    let guard = guard.spawn(move || done.send(answer(&machine, &config)));
    if guard.is_ok()
        && let Ok(Some(answer)) = answered.recv_timeout(machine::left(deadline))
    {
        // `print!` would panic when the harness has closed the pipe.
        let mut stdout = io::stdout();
        let _ = stdout.write_all(answer.as_bytes());
        let _ = stdout.flush();
    }
    ExitCode::SUCCESS
}

/// What to print for the payload on stdin, after the logs are written.
fn answer(machine: &Machine, config: &Config) -> Option<String> {
    let mut payload = Vec::new();
    io::stdin().read_to_end(&mut payload).ok()?;
    respond(payload, machine, config, &Online::new(machine, config))
}

fn respond(
    payload: Vec<u8>,
    machine: &Machine,
    config: &Config,
    network: &dyn Network,
) -> Option<String> {
    let (call, sender) = harness::call(&payload, config)?;
    drop(payload);
    let Some(call) = call else {
        return harness::no_opinion(sender);
    };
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
    harness::answer(&verdict, sender, || project.binary_change(&call.session_id))
}

#[cfg(test)]
mod tests;
