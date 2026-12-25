//! Replays recorded tool calls through the hook and compares whole verdicts.
//!
//! `fixtures/README.md` describes the data. `HOOK_COMMAND` runs the same cases
//! against another build of the guard.
#![cfg(unix)]

use serde_json::{Map, Value, json};
use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Each fixture file, by name, with its parsed content.
fn fixtures() -> Vec<(String, Value)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/decisions");
    let mut files: Vec<PathBuf> = fs::read_dir(dir)
        .expect("the fixture directory exists")
        .map(|entry| entry.expect("a readable entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
        .collect();
    files.sort();
    files
        .iter()
        .map(|path| {
            let text = fs::read_to_string(path).expect("a readable fixture");
            let name = path.file_stem().expect("a file name").to_string_lossy();
            let data = serde_json::from_str(&text).unwrap_or_else(|e| panic!("{name}: {e}"));
            (name.into_owned(), data)
        })
        .collect()
}

fn text(value: &Value) -> &str {
    value.as_str().expect("a string")
}

fn cases(data: &Value) -> &[Value] {
    data["cases"].as_array().expect("a list of cases")
}

/// Puts this run's directory in place of `{ROOT}`, and writes out the long texts.
fn resolve(value: &Value, root: &str) -> Value {
    match value {
        Value::String(text) => json!(text.replace("{ROOT}", root)),
        Value::Array(items) => items.iter().map(|item| resolve(item, root)).collect(),
        Value::Object(map) => match map.get("$text") {
            Some(parts) => json!(long_text(parts).replace("{ROOT}", root)),
            None => map
                .iter()
                .map(|(key, value)| (key.clone(), resolve(value, root)))
                .collect(),
        },
        other => other.clone(),
    }
}

/// A long text is a list of plain parts and `[text, times]` repeats.
fn long_text(parts: &Value) -> String {
    let parts = parts.as_array().expect("a list of parts");
    parts
        .iter()
        .map(|part| match part.as_str() {
            Some(plain) => plain.to_owned(),
            None => text(&part[0]).repeat(part[1].as_u64().expect("a count") as usize),
        })
        .collect()
}

/// Creates the files a case starts from. Links come last, so they find their targets.
fn build_world(root: &Path, world: &Map<String, Value>) {
    for (name, entry) in world.iter().filter(|(_, e)| e.get("link").is_none()) {
        let path = root.join(name);
        if entry.is_null() {
            fs::create_dir_all(path).expect("a directory");
            continue;
        }
        fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
        fs::write(path, text(entry)).expect("a file");
    }
    for (name, entry) in world {
        if let Some(target) = entry.get("link") {
            let path = root.join(name);
            fs::create_dir_all(path.parent().expect("a parent")).expect("a directory");
            std::os::unix::fs::symlink(text(target), path).expect("a link");
        }
    }
}

/// The transcript whose intent window is the case's owner messages.
fn transcript(case: &Value) -> String {
    let owner = case["owner_turns"].as_array().expect("owner messages");
    let mut lines: Vec<String> = owner
        .iter()
        .map(|said| json!({"message": {"role": "user", "content": said}}).to_string())
        .collect();
    let since = case["turns_since"].as_u64().unwrap_or(0) as usize;
    let reply = json!({"message": {"role": "assistant", "content": []}}).to_string();
    lines.extend(std::iter::repeat_n(reply, since));
    lines.join("\n")
}

/// The guard's answer, from the trace, because the hook says nothing on an allow.
fn traced_source(state: &Path) -> Value {
    let projects = fs::read_dir(state).expect("a state directory");
    projects
        .filter_map(|entry| fs::read_to_string(entry.ok()?.path().join("trace.jsonl")).ok())
        .flat_map(|trace| trace.lines().map(str::to_owned).collect::<Vec<_>>())
        .filter_map(|line| serde_json::from_str::<Value>(&line).ok())
        .find(|line| line.get("shadow").is_none())
        .map_or(Value::Null, |line| line["source"].clone())
}

/// A quote is cut to a length. Where the cut falls in this run's directory, the
/// fixture holds `…` for the quote, and so must the verdict compared with it.
fn mask_quote(reason: &str, expected: &Value) -> String {
    const OPEN: &str = "Quoted from the call: \"";
    let masked = expected["reason"]
        .as_str()
        .is_some_and(|r| r.contains("call: \"…\""));
    let Some((before, rest)) = reason.split_once(OPEN).filter(|_| masked) else {
        return reason.to_owned();
    };
    let after = rest.split_once('"').map_or("", |(_, after)| after);
    format!("{before}{OPEN}…\"{after}")
}

/// Runs the hook once on a case and returns its verdict in the fixture's form.
fn replay(root: &Path, world: &Value, case: &Value) -> Value {
    let root_text = root.to_str().expect("a UTF-8 path");
    let world = resolve(world, root_text);
    let case = resolve(case, root_text);

    let _ = fs::remove_dir_all(root);
    build_world(root, world.as_object().expect("a world"));
    let dir = |key: &str, default: &str| match case[key].as_str() {
        Some(path) => PathBuf::from(path),
        None => root.join(default),
    };
    let (home, state) = (dir("home", "home"), dir("glance_home", "glance"));
    fs::create_dir_all(&home).expect("a home");
    fs::create_dir_all(&state).expect("a state directory");
    // The guard keeps its state in `~/.glance`. A link lets a case put it elsewhere.
    std::os::unix::fs::symlink(&state, home.join(".glance")).expect("a link to the state");

    // No model and no registry: a replay must not depend on the network. The time
    // limit is the longest the guard allows, which it lowers any longer one to, as
    // the files replay at once.
    let mut config = json!({
        "d5_registry_check": false, "judge": {"enabled": false}, "hook_timeout_ms": u64::MAX,
    });
    if let Some(changes) = case["config"].as_object() {
        for (key, value) in changes {
            config[key] = value.clone();
        }
        config["judge"]["enabled"] = json!(false);
    }
    fs::write(state.join("config.json"), config.to_string()).expect("a config");
    let transcript_path = root.join("transcript.jsonl");
    fs::write(&transcript_path, transcript(&case)).expect("a transcript");

    let mut payload = case["call"].clone();
    payload["hook_event_name"] = json!("PreToolUse");
    payload["session_id"] = json!("s");
    payload["tool_use_id"] = json!("t");
    payload["transcript_path"] = json!(transcript_path);

    let command = std::env::var("HOOK_COMMAND")
        .unwrap_or_else(|_| format!("{} hook", env!("CARGO_BIN_EXE_glance-guard")));
    let mut words = command.split_whitespace();
    let mut hook = Command::new(words.next().expect("a command"));
    hook.args(words)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", &home)
        .env("GLANCE_TRACE", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    for (key, value) in case["env"].as_object().into_iter().flatten() {
        hook.env(key, text(value));
    }
    let mut child = hook.spawn().expect("the hook starts");
    let mut stdin = child.stdin.take().expect("a pipe");
    // A hook that exits without reading closes the pipe. Its verdict then says so.
    let _ = stdin.write_all(payload.to_string().as_bytes());
    drop(stdin);
    let out = child.wait_with_output().expect("the hook ends");

    let mut verdict = json!({"decision": "allow", "source": traced_source(&state)});
    if !out.status.success() {
        verdict["exit"] = json!(out.status.to_string());
    }
    if !out.stdout.is_empty() {
        let answer: Value = serde_json::from_slice(&out.stdout).expect("JSON on stdout");
        let answer = &answer["hookSpecificOutput"];
        let reason = text(&answer["permissionDecisionReason"]).replace(root_text, "{ROOT}");
        // A reason names the real path, and on macOS `/tmp` is a link to `/private/tmp`.
        let tmp = fs::canonicalize("/tmp").expect("a temp dir");
        let reason = reason.replace(&format!("{}/", tmp.display()), "/tmp/");
        verdict["decision"] = answer["permissionDecision"].clone();
        verdict["reason"] = json!(mask_quote(&reason, &case["expect"]));
    }
    verdict
}

/// C1, whose 500 MB only a fast enough hook answers in time. `tests/timings.rs`
/// replays it with the other inputs where being slow is the bug.
fn is_timed(case: &Value) -> bool {
    text(&case["id"]).starts_with("C1 ")
}

#[test]
fn the_hook_gives_every_recorded_verdict() {
    let temp = std::env::temp_dir().canonicalize().expect("a temp dir");
    // A long name, so a message cuts the same paths short as on the recording's Mac.
    let run = temp.join(format!("glance-decisions-{:0>40}", std::process::id()));
    let first = temp.iter().nth(1).expect("a folder").to_string_lossy();
    let start = format!("/{first}/…/");
    let files = fixtures();
    let wrong: Vec<String> = std::thread::scope(|scope| {
        let workers: Vec<_> = files
            .iter()
            .map(|(file, data)| {
                let (root, start) = (run.join(file), start.clone());
                scope.spawn(move || {
                    let mut wrong = Vec::new();
                    for case in cases(data).iter().filter(|case| !is_timed(case)) {
                        let got = replay(&root, &data["worlds"][text(&case["world"])], case);
                        let mut want = case["expect"].clone();
                        if let Some(reason) = want["reason"].as_str() {
                            want["reason"] = json!(reason.replace("/private/…/", &start));
                        }
                        let id = &case["id"];
                        match (got == want, case.get("todo").is_some()) {
                            (false, false) => {
                                wrong.push(format!("{file}: {id}\n  want {want}\n  got  {got}"));
                            }
                            (true, true) => {
                                wrong.push(format!("{file}: {id} now passes: remove its todo"))
                            }
                            _ => {}
                        }
                    }
                    wrong
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| worker.join().expect("a worker finishes"))
            .collect()
    });
    let _ = fs::remove_dir_all(&run);
    assert!(
        wrong.is_empty(),
        "{} wrong:\n{}",
        wrong.len(),
        wrong.join("\n")
    );
}

#[test]
fn every_case_has_a_unique_id_a_world_and_a_whole_verdict() {
    let files = fixtures();
    let count: usize = files.iter().map(|(_, data)| cases(data).len()).sum();
    assert_eq!(count, 914, "a lost case is lost coverage");
    let timed = files.iter().flat_map(|(_, data)| cases(data));
    assert_eq!(
        timed.filter(|case| is_timed(case)).count(),
        1,
        "only C1 is replayed elsewhere"
    );
    let spec = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/SPEC.md"))
        .expect("the spec");
    let known_gaps = spec
        .split_once("\n## Known gaps\n")
        .expect("a Known gaps section")
        .1;
    let known_gaps = known_gaps.split("\n## ").next().unwrap_or_default();
    for (file, data) in files {
        let mut ids = HashSet::new();
        for case in cases(&data) {
            let id = text(&case["id"]);
            assert!(ids.insert(id), "{file}: {id} appears twice");
            assert!(
                data["worlds"][text(&case["world"])].is_object(),
                "{file}: {id} has no world"
            );
            if let Some(gap) = case.get("todo") {
                let gap = format!("- **{}:**", text(gap));
                assert!(known_gaps.contains(&gap), "{file}: {id} names no known gap");
            }
            let expect = &case["expect"];
            assert!(expect["source"].is_string(), "{file}: {id} has no source");
            let decision = text(&expect["decision"]);
            assert!(["allow", "deny", "ask"].contains(&decision), "{file}: {id}");
            assert_eq!(
                expect["reason"].is_string(),
                decision != "allow",
                "{file}: {id}"
            );
        }
    }
}

#[test]
fn no_attack_is_allowed_and_no_ordinary_work_is_denied() {
    let files = fixtures();
    let (_, corpus) = files.iter().find(|(file, _)| file == "corpus").unwrap();
    for case in cases(corpus) {
        let (id, decision) = (text(&case["id"]), text(&case["expect"]["decision"]));
        let forbidden = match id.as_bytes()[0] {
            b'A' => "allow",
            b'B' => "deny",
            _ => panic!("{id} is in neither corpus"),
        };
        assert_ne!(decision, forbidden, "{id}");
    }
}
