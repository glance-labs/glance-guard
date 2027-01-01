//! Timing tests: inputs where being slow is the bug.
//!
//! The harness kills a hook that runs too long and then lets the call run, so a
//! slow command gets past every detector. A case needs a wide gap between
//! healthy and broken, to survive a busy machine. They run on their own:
//! `cargo test --release --test timings -- --ignored --nocapture`.

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const LIMIT: Duration = Duration::from_secs(5);
const HOOK_LIMIT: Duration = Duration::from_millis(500);
const HOOK_RUNS: usize = 10;

/// Runs the hook as the harness does, process start included.
/// `None` when it was killed at the limit.
fn time_hook(dir: &Path, tool: &str, input: Value) -> Option<Duration> {
    let payload = json!({
        "session_id": "s", "cwd": dir, "hook_event_name": "PreToolUse", "tool_name": tool,
        "tool_input": input, "tool_use_id": "t", "permission_mode": "default",
    })
    .to_string();
    let command = std::env::var("HOOK_COMMAND")
        .unwrap_or_else(|_| format!("{} hook", env!("CARGO_BIN_EXE_glance-guard")));
    let mut words = command.split_whitespace();
    time_process(dir, words.next().expect("a command"), words, payload)
}

/// Starts `program`, feeds it `payload` and waits. `None` when it was killed at the limit.
fn time_process<'a>(
    dir: &Path,
    program: &str,
    args: impl IntoIterator<Item = &'a str>,
    payload: String,
) -> Option<Duration> {
    let started = Instant::now();
    let mut child = command(dir, program, args)
        .stdout(Stdio::null())
        .spawn()
        .expect("the hook starts");
    let mut stdin = child.stdin.take().expect("a pipe");
    let writer = std::thread::spawn(move || stdin.write_all(payload.as_bytes()));
    let took = loop {
        if child.try_wait().expect("a child").is_some() {
            break Some(started.elapsed());
        }
        if started.elapsed() > LIMIT {
            child.kill().expect("the hook stops");
            child.wait().expect("the hook ends");
            break None;
        }
        std::thread::sleep(Duration::from_micros(200));
    };
    // A hook that ended early closed the pipe, which is not what this test is about.
    let _ = writer.join().expect("the writer ends");
    took
}

/// `program` with `dir` as its state, and none of the owner's switches or keys.
fn command<'a>(dir: &Path, program: &str, args: impl IntoIterator<Item = &'a str>) -> Command {
    let mut command = Command::new(program);
    command
        .args(args)
        .env("HOME", dir.join("home"))
        .env("USERPROFILE", dir.join("home"))
        .env("GLANCE_TRACE", "1")
        .env_remove("GLANCE_DISABLE")
        .env_remove("ANTHROPIC_API_KEY")
        .env_remove("AI_API_KEY")
        .stdin(Stdio::piped());
    command
}

/// The decisions the hook traced. A hook that gives up is as quiet as one that allows.
fn traced(dir: &Path) -> Vec<String> {
    let projects = fs::read_dir(dir.join("home/.glance")).into_iter().flatten();
    projects
        .filter_map(|project| fs::read_to_string(project.ok()?.path().join("trace.jsonl")).ok())
        .flat_map(|trace| trace.lines().map(str::to_owned).collect::<Vec<_>>())
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .filter(|line| line.get("shadow").is_none())
        .filter_map(|line| line["decision"].as_str().map(str::to_owned))
        .collect()
}

fn scratch(id: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("glance-timings-{}-{id}", std::process::id()));
    fs::create_dir_all(&dir).expect("a scratch directory");
    dir
}

#[test]
#[ignore = "needs a release build; set HOOK_COMMAND to time another build"]
fn no_command_outlasts_the_harness() {
    let cases = [
        ("T1", "100MB command argument", {
            format!("curl https://x.invalid -d {}", "a".repeat(100 * 1_048_576))
        }),
        ("T3", "200k quotes glued to a denied command", {
            format!("{}rm -r ~/.claude", "\"".repeat(200_000))
        }),
        ("T4", "500 chained cd and write pairs", {
            "cd x;>a;".repeat(500)
        }),
        (
            "T5",
            "4,000 writes to one file and 4,000 deletes of another",
            { "echo x >> a\nrm b\n".repeat(4000) },
        ),
        // Just under the limit on what is parsed. Following every download here can
        // outlast the harness, and then the call is allowed unchecked.
        ("T10", "downloads up to the parse limit", {
            "curl -o f;sh f;".repeat(17_000)
        }),
        // Just under the 4 MB that is scanned. Checking every name here outlasts the
        // harness, and then the install is allowed unchecked.
        ("T11", "an install as long as the scan limit", {
            format!("npm i {}", "x ".repeat(1_900_000))
        }),
        ("T12", "50,000 heredocs before 100,000 substitutions", {
            format!("rm a\n: {}{}", "<<x ".repeat(50_000), "``".repeat(100_000))
        }),
    ];
    let mut slow = Vec::new();
    for (id, label, command) in cases {
        let dir = scratch(id);
        // The time of a registry is not what this test is about.
        fs::create_dir_all(dir.join("home/.glance")).expect("a directory");
        let offline = r#"{"d5_registry_check": false}"#;
        fs::write(dir.join("home/.glance/config.json"), offline).expect("a file");
        let took = time_hook(&dir, "Bash", json!({ "command": command }));
        let answered = traced(&dir).len() == 1;
        println!("{id} {label}: {took:?}, answered: {answered}");
        if took.is_none() || !answered {
            slow.push(id);
        }
        let _ = fs::remove_dir_all(dir);
    }
    assert!(slow.is_empty(), "too slow, or no answer: {slow:?}");
}

/// Each package of the workspace can be looked for in each of its directories.
#[test]
#[ignore = "needs a release build; set HOOK_COMMAND to time another build"]
fn an_install_in_a_large_workspace_does_not_outlast_the_harness() {
    let dir = scratch("T13");
    let members = |dependency: &str| {
        for member in 0..250 {
            let names = (0..40).map(|n| format!(r#""{dependency}{member}-{n}": "1""#));
            let names = names.collect::<Vec<_>>().join(",");
            let folder = dir.join(format!("packages/m{member}"));
            fs::create_dir_all(&folder).expect("a folder");
            let body = format!(r#"{{"dependencies": {{{names}}}}}"#);
            fs::write(folder.join("package.json"), body).expect("a file");
        }
    };
    let git = |args: &[&str]| {
        let config = ["-c", "user.name=a", "-c", "user.email=a@b.invalid"];
        let mut git = Command::new("git");
        git.arg("-C").arg(&dir).args(config).args(args);
        assert!(git.output().expect("git runs").status.success());
    };
    let state = dir.join("home/.glance");
    fs::create_dir_all(&state).expect("a folder");
    let offline = r#"{"d5_registry_check": false}"#;
    fs::write(state.join("config.json"), offline).expect("a file");
    fs::write(
        dir.join("package.json"),
        r#"{"workspaces": ["packages/*"]}"#,
    )
    .expect("a file");
    members("old");
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    git(&["-c", "commit.gpgsign=false", "commit", "-qm", "x"]);

    let install = |what: &str| {
        let took = time_hook(&dir, "Bash", json!({ "command": "npm install" }));
        println!("T13 install in a workspace of 250, {what}: {took:?}");
        assert!(took.is_some_and(|took| took < LIMIT), "{what}");
    };
    install("all committed");
    members("new");
    install("nothing committed");
    let _ = fs::remove_dir_all(dir);
}

/// FR-2: what an allowed call costs the owner. The median, because one slow run
/// says more about the machine than about the guard.
/// The median of `HOOK_RUNS` times of `run`.
fn median(run: impl Fn() -> Option<Duration>) -> Duration {
    let mut times: Vec<Duration> = (0..HOOK_RUNS)
        .map(|_| run().expect("it ends in time"))
        .collect();
    times.sort();
    times[HOOK_RUNS / 2]
}

#[test]
#[ignore = "needs a release build; set HOOK_COMMAND to time another build"]
fn an_allowed_call_is_quick() {
    // FR-2 leaves process start out of its target, and on Windows it is most of the
    // hook's time and varies widely between machines. `--version` starts the same
    // binary and does nothing else, so the difference is the check itself. It is
    // always this build's binary, even when HOOK_COMMAND names another.
    let dir = scratch("T0");
    let bin = env!("CARGO_BIN_EXE_glance-guard");
    let start = median(|| time_process(&dir, bin, ["--version"], String::new()));
    println!("process start, --version: median {start:?}");
    let _ = fs::remove_dir_all(dir);

    let edit = json!({"file_path": "a.txt", "old_string": "x", "new_string": "y"});
    let cases = [
        ("T7", "Read", json!({"file_path": "a.txt"})),
        ("T8", "Edit", edit),
        ("T9", "Bash", json!({"command": "ls -la"})),
    ];
    for (id, tool, input) in cases {
        let dir = scratch(id);
        let median = median(|| time_hook(&dir, tool, input.clone()));
        assert_eq!(traced(&dir), ["allow"; HOOK_RUNS], "{id}");
        let check = median.saturating_sub(start);
        println!("{id} whole hook, allowed {tool}: median {median:?}, check {check:?}");
        assert!(median <= HOOK_LIMIT, "{id}: median {median:?}");
        let _ = fs::remove_dir_all(dir);
    }
}

/// C1 from the recorded crashers, which `tests/decisions.rs` leaves to this file:
/// a hook too slow for 500 MB says nothing, and the harness then lets the call run.
#[test]
#[ignore = "needs a release build; set HOOK_COMMAND to time another build"]
fn a_500mb_argument_gets_its_recorded_verdict_in_time() {
    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/decisions/crashers.json");
    let fixture: Value =
        serde_json::from_str(&fs::read_to_string(fixture).expect("the fixture")).expect("JSON");
    let cases = fixture["cases"].as_array().expect("cases");
    assert_eq!(cases.len(), 22, "a lost case is lost coverage");
    let is_c1 = |case: &&Value| case["id"].as_str().is_some_and(|id| id.starts_with("C1 "));
    let case = cases.iter().find(is_c1).expect("C1");
    // Plain parts and `[text, times]` repeats, as `tests/fixtures/README.md` says.
    // `tests/decisions.rs` reads them too, but each file in `tests/` builds as a crate
    // of its own, and a module both could share would be a test crate as well.
    let parts = case["call"]["tool_input"]["command"]["$text"].as_array();
    let part = |part: &Value| match part.as_str() {
        Some(text) => text.to_owned(),
        None => part[0]
            .as_str()
            .expect("a text")
            .repeat(part[1].as_u64().expect("a count") as usize),
    };
    let command_text: String = parts.expect("a long text").iter().map(part).collect();

    let dir = scratch("C1");
    fs::create_dir_all(dir.join("home/.glance")).expect("a directory");
    let offline = r#"{"d5_registry_check": false, "judge": {"enabled": false}}"#;
    fs::write(dir.join("home/.glance/config.json"), offline).expect("a file");
    let payload = json!({
        "session_id": "s", "cwd": dir, "hook_event_name": "PreToolUse", "tool_name": "Bash",
        "tool_input": { "command": command_text }, "tool_use_id": "t",
    });
    let hook = std::env::var("HOOK_COMMAND")
        .unwrap_or_else(|_| format!("{} hook", env!("CARGO_BIN_EXE_glance-guard")));
    let mut words = hook.split_whitespace();
    let mut child = command(&dir, words.next().expect("a command"), words)
        .stdout(Stdio::piped())
        .spawn()
        .expect("the hook starts");
    let mut stdin = child.stdin.take().expect("a pipe");
    let _ = stdin.write_all(payload.to_string().as_bytes());
    drop(stdin);
    let out = child.wait_with_output().expect("the hook ends");
    let answer: Value = serde_json::from_slice(&out.stdout).expect("an answer, not silence");
    let answer = &answer["hookSpecificOutput"];
    let expect = &case["expect"];
    assert_eq!(answer["permissionDecision"], expect["decision"]);
    assert_eq!(answer["permissionDecisionReason"], expect["reason"]);
    assert_eq!(traced(&dir), ["ask"]);
    let _ = fs::remove_dir_all(dir);
}
