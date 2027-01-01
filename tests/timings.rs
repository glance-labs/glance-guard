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
        // Each name can be a manifest in each directory, and saving one reads the disk.
        ("T13", "2,000 manifests in 2,000 directories", {
            let cds = "cd x;cd ..;".repeat(1_000);
            let names: String = (0..2_000).map(|n| format!(">d{n}/package.json;")).collect();
            format!("{cds}{names}npm i")
        }),
        // A limit for each script would multiply: 8 runs of 8 runs of 8 runs.
        ("T15", "scripts that run each other eight times", {
            let words = "echo 'a' b ".repeat(100_000);
            let body = "echo x > package.json; cd ui\n".repeat(400) + &words;
            nested_scripts(&body)
        }),
        ("T16", "a script and 100,000 mentions of it", {
            let mentions = "a.sh ".repeat(100_000);
            format!("cat > a.sh <<'EOF'\nx\nEOF\necho {mentions}\nbash {mentions}\nnpm i")
        }),
        ("T17", "a small script that goes nowhere, nested", {
            nested_scripts(&format!("echo {}\n>package.json", "cd . ".repeat(760)))
        }),
        ("T18", "39,000 directory changes that go nowhere", {
            format!("{}npm i;echo x>package.json", "cd .;".repeat(39_000))
        }),
        ("T19", "1,000 heredocs before 60,000 pipes", {
            let heredocs: String = (0..1_000).map(|n| format!("<<E{n} ")).collect();
            format!(
                "npm i\ncat {heredocs}{}\npackage.json",
                "| a ".repeat(60_000)
            )
        }),
        ("T20", "30,000 of the same install, in nested scripts", {
            nested_scripts(&("npm i;".repeat(30_000) + "\necho x > package.json"))
        }),
        ("T21", "45,000 programs that each run the next one", {
            format!("{}\nnpm i;echo x > package.json", "npx ".repeat(45_000))
        }),
        ("T22", "an install in each of 1,300 nested directories", {
            let installs = (0..1_300).map(|n| format!("cd d{n};npm i;"));
            installs.collect::<String>() + "\nnpm i;echo x > package.json"
        }),
        (
            "T23",
            "20,000 different installs from a changed manifest",
            {
                let installs = (0..20_000).map(|n| format!("npm i --prefix d{n};"));
                "echo x > package.json;".to_owned() + &installs.collect::<String>()
            },
        ),
        // Each has its own limit, and those would multiply.
        ("T24", "100 installs of 400 files each", {
            let files = |n| (0..200).map(move |i| format!("-r {n}/{i} -e ./{n}/{i} "));
            let install = |n| format!("pip install {};", files(n).collect::<String>());
            "echo x > package.json;".to_owned() + &(0..100).map(install).collect::<String>()
        }),
        ("T25", "100 installs, each in 500 directories", {
            let install = |n| format!("pip install -r {n} -e ./{n};");
            let installs: String = (0..100).map(install).collect();
            let runs: String = (0..8).map(|n| format!("cd {n};bash u.sh;")).collect();
            let script = format!("# {installs}\nu.sh\n{runs}");
            let script = nested_scripts(&format!("cat > u.sh <<'u.sh'\n{script}"));
            format!("echo x > package.json;{script};{installs}")
        }),
        ("T26", "500 paths to one directory, each from 500 others", {
            let installs: String = (0..500).map(|n| format!("npm i -C ~/{n}/..;")).collect();
            let runs: String = (0..8).map(|n| format!("cd {n};bash u.sh;")).collect();
            let script = format!("# {installs}\nu.sh\n{runs}");
            let script = nested_scripts(&format!("cat > u.sh <<'u.sh'\n{script}"));
            format!("echo x > ~/package.json;{script};{installs}")
        }),
        ("T27", "25,000 text files given to a program", {
            let files: String = (0..25_000).map(|n| format!("{n}.txt ")).collect();
            format!("echo x > package.json;npm i;node x {files}")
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

/// Three scripts, where each runs the next one eight times.
fn nested_scripts(body: &str) -> String {
    ["u.sh", "t.sh", "s.sh"]
        .iter()
        .fold(body.to_owned(), |inner, name| {
            let runs = format!("bash {name}\n").repeat(8);
            format!("cat > {name} <<'{name}'\n{inner}\n{name}\n{runs}")
        })
        + "npm i"
}

/// Each install reads the manifest of every member, in each directory it can run in.
#[test]
#[ignore = "needs a release build; set HOOK_COMMAND to time another build"]
fn installs_in_a_large_workspace_do_not_outlast_the_harness() {
    let dir = scratch("T14");
    let put = |name: &str, body: &str| {
        let path = dir.join(name);
        fs::create_dir_all(path.parent().expect("a folder")).expect("a folder");
        fs::write(path, body).expect("a file");
    };
    let offline = r#"{"d5_registry_check": false}"#;
    put("home/.glance/config.json", offline);
    put("package.json", r#"{"workspaces": ["packages/*"]}"#);
    for n in 0..250 {
        put(&format!("packages/m{n}/package.json"), "{}");
    }
    let edit = json!({"file_path": "packages/m3/package.json", "old_string": "x"});
    time_hook(&dir, "Edit", edit).expect("it ends in time");
    let gained = r#"{"dependencies": {"new": "1"}}"#;
    put("packages/m3/package.json", gained);
    let install = |n| format!("cd packages/m{n} && npm install && cd ../.. && ");
    let command: String = (0..200).map(install).collect();
    let took = time_hook(&dir, "Bash", json!({ "command": command + "true" }));
    println!("T14 200 installs in a workspace of 250: {took:?}");
    assert_eq!(traced(&dir), ["allow"; 2]);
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
