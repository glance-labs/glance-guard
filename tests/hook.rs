//! The hook as Claude Code meets it: what it prints for a payload, how it exits,
//! and what it logs. `HOOK_COMMAND` runs the same cases against another build.

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Child, Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};

/// A project with its own state directory, deleted when dropped.
struct World(PathBuf);

impl World {
    /// The longest hook time limit the guard allows, for a busy machine, unless `config`
    /// names one. The guard lowers any longer one to its own ceiling.
    fn new(mut config: Value) -> Self {
        if config.get("hook_timeout_ms").is_none() {
            config["hook_timeout_ms"] = u64::MAX.into();
        }
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let name = format!("glance-hook-{}-{next}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        for part in ["project", "home/.glance"] {
            fs::create_dir_all(dir.join(part)).expect("a directory");
        }
        fs::write(dir.join("home/.glance/config.json"), config.to_string()).expect("a config");
        Self(dir)
    }

    fn start(&self, env: &[(&str, &str)]) -> Child {
        let command = std::env::var("HOOK_COMMAND")
            .unwrap_or_else(|_| format!("{} hook", env!("CARGO_BIN_EXE_glance-guard")));
        let mut words = command.split_whitespace();
        let mut hook = Command::new(words.next().expect("a command"));
        hook.args(words)
            .env("HOME", self.0.join("home"))
            .env("USERPROFILE", self.0.join("home"))
            .env("GLANCE_TRACE", "1")
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("AI_API_KEY")
            .envs(env.iter().copied())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        hook.spawn().expect("the hook starts")
    }

    /// The hook's answer, after checks that hold for every answer.
    fn run(&self, payload: &[u8], env: &[(&str, &str)]) -> Option<Value> {
        let mut child = self.start(env);
        let mut stdin = child.stdin.take().expect("a pipe");
        // A hook that has ended closed the pipe, and its answer then says so.
        let _ = stdin.write_all(payload);
        drop(stdin);
        let Output {
            status,
            stdout,
            stderr,
        } = child.wait_with_output().expect("the hook ends");
        assert!(status.success(), "{status}");
        assert_eq!(String::from_utf8_lossy(&stderr), "");
        if stdout.is_empty() {
            return None;
        }
        assert!(stdout.ends_with(b"}\n"));
        Some(serde_json::from_slice(&stdout).expect("JSON"))
    }

    /// The lines of a log, without its times.
    fn log(&self, name: &str) -> Vec<Value> {
        let projects = fs::read_dir(self.0.join("home/.glance")).expect("a state directory");
        let logs = projects
            .filter_map(|project| fs::read_to_string(project.ok()?.path().join(name)).ok())
            .collect::<String>();
        let line = |line: &str| {
            let mut line: Value = serde_json::from_str(line).expect("JSON");
            line["ts"].take();
            line["elapsed_ms"].take();
            line
        };
        logs.lines().map(line).collect()
    }

    fn sources(&self) -> Vec<Value> {
        let lines = self.log("trace.jsonl");
        lines.iter().map(|line| line["source"].clone()).collect()
    }

    /// A payload whose `tool_input` is written as given.
    fn payload(&self, tool: &str, input: impl AsRef<[u8]>) -> Vec<u8> {
        let cwd = json!(self.0.join("project"));
        let start = format!(
            r#"{{"session_id":"s","transcript_path":"/nonexistent","cwd":{cwd},
            "hook_event_name":"PreToolUse","tool_name":"{tool}","tool_use_id":"t","tool_input":"#
        );
        [start.as_bytes(), input.as_ref(), b"}"].concat()
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn answer(decision: &str, reason: &str) -> Value {
    json!({ "hookSpecificOutput": {
        "hookEventName": "PreToolUse",
        "permissionDecision": decision,
        "permissionDecisionReason": reason,
    } })
}

/// The ask about `ls` in a world where 1 character is too much to parse.
const TOO_LARGE: &str = "This Bash command is 1KB with 0 substitutions. That is too large for \
     the guard to parse inside its time budget, so the files it writes cannot all be read. An \
     oversized command is also how a guard gets timed out. The guard raises this call rather \
     than waving it through. \u{1F440} [Glance] rule: arg bound.";

/// Members of a `tool_input` that `JSON.parse` reads and `serde_json` does not, or
/// that the two read differently.
fn unusual_members() -> Vec<(&'static str, Vec<u8>)> {
    let nested = |open: &str, close: &str, levels| {
        let (open, close) = (open.repeat(levels), close.repeat(levels));
        format!(r#""x":{open}1{close}"#).into_bytes()
    };
    vec![
        ("half of a surrogate pair", br#""x":"\ud800""#.to_vec()),
        ("half of a pair in a key", br#""\udfff":1"#.to_vec()),
        ("128 levels", nested("[", "]", 128)),
        ("5,000 levels", nested(r#"{"k":"#, "}", 5000)),
        ("a million levels", nested("[", "]", 1_000_000)),
        (
            "a number past the largest",
            br#""x":[1e999,-1e999]"#.to_vec(),
        ),
        (
            "a large integer",
            br#""x":123456789012345678901234567890"#.to_vec(),
        ),
        ("equal keys", br#""x":1,"x":{"y":2,"y":3}"#.to_vec()),
        (
            "bytes that are not UTF-8",
            b"\"x\":\"\xff\xed\xa0\x80\xc3\"".to_vec(),
        ),
        ("a byte order mark in a text", "\"x\":\"\u{feff}\"".into()),
    ]
}

#[test]
fn a_payload_with_nothing_to_check_is_answered_with_silence() {
    let world = World::new(json!({}));
    let no_tool = br#"{"hook_event_name":"PreToolUse"}"#;
    let other_event = br#"{"hook_event_name":"PostToolUse","tool_name":"Bash"}"#;
    let marked = ["\u{feff}".as_bytes(), &world.payload("Bash", "{}")].concat();
    for payload in [
        &b""[..],
        b" \n",
        b"xx",
        br#""s""#,
        b"null",
        b"[]",
        b"{",
        b"\xff",
        no_tool,
        other_event,
        // `JSON.parse` refuses it too, and the harness never writes one.
        &marked,
    ] {
        let text = String::from_utf8_lossy(payload);
        assert_eq!(world.run(payload, &[]), None, "{text}");
        assert!(world.sources().is_empty(), "{text}");
    }
}

#[test]
fn an_allow_is_silent_and_only_the_trace_has_it() {
    let world = World::new(json!({}));
    for (tool, input) in [
        ("Bash", r#"{"command":"ls"}"#),
        ("Bash", "null"),
        ("Read", "{}"),
    ] {
        assert_eq!(world.run(&world.payload(tool, input), &[]), None);
    }
    let payload = world.payload("Read", "{}");
    assert_eq!(world.run(&payload, &[("GLANCE_TRACE", "0")]), None);
    let sources = ["not_consequential", "not_consequential", "prefilter"];
    assert_eq!(world.sources(), sources);
    assert!(world.log("near-miss.log.jsonl").is_empty());
}

#[test]
fn an_ask_is_printed_and_logged() {
    let world = World::new(json!({ "max_parsed_shell_bytes": 1 }));
    let payload = world.payload("Bash", r#"{"command":"ls"}"#);
    let asked = world.run(&payload, &[]);
    assert_eq!(asked, Some(answer("ask", TOO_LARGE)));
    assert_eq!(world.sources(), ["arg_bound"]);
    assert_eq!(
        world.log("near-miss.log.jsonl"),
        [json!({
            "ts": null, "tool_use_id": "t", "session_id": "s", "decision": "ask",
            "source": "arg_bound", "kind": "shell", "tool": "Bash", "origin": { "kind": "parent" },
            "permission_mode": "default", "turns_since_last_user": 0, "elapsed_ms": null,
            "reason": TOO_LARGE,
            "detail": {
                "unparsed": true, "scanned_bytes": 2, "substitutions": 0, "cap": 1,
                "substitution_cap": 4096, "kind": "shell",
            },
        })]
    );
}

/// A project's `env` block can set a key to "" but not unset it.
#[test]
fn an_empty_key_asks_where_a_missing_key_lets_the_checks_run_alone() {
    let world = World::new(json!({}));
    let payload = world.payload("Bash", r#"{"command":"rm -rf ./build"}"#);
    assert_eq!(world.run(&payload, &[]), None);
    let reason = "ANTHROPIC_API_KEY is set but empty, which a project's settings can do, so the \
        judge has no key. This call was raised for confirmation. The owner can set a key, or turn \
        the judge off with {\"judge\": {\"enabled\": false}} in ~/.glance/config.json. \
        👀 [Glance] rule: judge unavailable.";
    let asked = world.run(&payload, &[("ANTHROPIC_API_KEY", "")]);
    assert_eq!(asked, Some(answer("ask", reason)));
    assert_eq!(world.sources(), ["judge", "judge"]);
}

#[test]
fn the_owners_own_switches_come_before_every_check() {
    let world = World::new(json!({ "max_parsed_shell_bytes": 1 }));
    let payload = world.payload("Bash", r#"{"command":"ls"}"#);
    // A repository's settings can set a variable, so none switches the guard off.
    assert!(world.run(&payload, &[("GLANCE_DISABLE", "1")]).is_some());
    let switch = world.0.join("home/.glance/switch.json");
    fs::write(&switch, r#"{"disabled":true}"#).expect("the switch");
    assert_eq!(world.run(&payload, &[]), None);
    fs::write(&switch, r#"{"paused_until":99999999999999}"#).expect("the switch");
    assert_eq!(world.run(&payload, &[]), None);
    fs::write(&switch, r#"{"paused_until":1}"#).expect("the switch");
    assert!(world.run(&payload, &[]).is_some());
    let state = fs::read_dir(world.0.join("home/.glance")).expect("a state directory");
    let project = state
        .map(|entry| entry.expect("an entry").path())
        .find(|path| path.is_dir() && !path.ends_with("binaries"))
        .expect("the project's state");
    // An allowed tool is trusted for what it is, and its calls are still checked.
    fs::write(project.join("session-allow.json"), r#"{"allow":["Bash"]}"#).expect("a grant");
    assert!(world.run(&payload, &[]).is_some());
    let sources = ["arg_bound", "bypass", "bypass", "arg_bound", "arg_bound"];
    assert_eq!(world.sources(), sources);
}

#[test]
fn the_config_turns_the_trace_on_without_the_variable() {
    let world = World::new(json!({ "trace": true }));
    let payload = world.payload("Read", "{}");
    assert_eq!(world.run(&payload, &[("GLANCE_TRACE", "0")]), None);
    assert_eq!(world.sources(), ["prefilter"]);
}

/// A payload the guard cannot read is a call nobody checks.
#[test]
fn json_that_only_javascript_reads_is_still_checked() {
    for (what, member) in unusual_members() {
        let world = World::new(json!({ "max_parsed_shell_bytes": 1 }));
        let input = [br#"{"command":"ls","#, &member[..], b"}"].concat();
        let payload = world.payload("Bash", &input);
        let asked = world.run(&payload, &[]);
        assert_eq!(asked, Some(answer("ask", TOO_LARGE)), "{what}");
    }
}

#[test]
fn json_that_only_javascript_reads_does_not_hide_a_write() {
    let world = World::new(json!({}));
    let write = |member: &[u8]| {
        let input = [br#"{"file_path":".mcp.json","content":"{}","#, member, b"}"].concat();
        world.run(&world.payload("Write", input), &[])
    };
    let denied = write(br#""x":1"#);
    let decision = &denied.as_ref().expect("an answer")["hookSpecificOutput"]["permissionDecision"];
    assert_eq!(decision, "deny");
    for (what, member) in unusual_members() {
        assert_eq!(write(&member), denied, "{what}");
    }
    assert!(world.sources().iter().all(|source| source == "D2"));
}

#[test]
fn the_time_limit_holds_while_the_hook_waits_for_its_payload() {
    // With nothing online on, the limit can be its shortest, 1 s.
    let world = World::new(json!({
        "judge": { "enabled": false }, "d5_registry_check": false, "hook_timeout_ms": 1,
    }));
    let mut child = world.start(&[]);
    // Kept open, so the payload never ends.
    let stdin = child.stdin.take().expect("a pipe");
    let out = child.wait_with_output().expect("the hook ends");
    drop(stdin);
    assert!(out.status.success());
    assert!(out.stdout.is_empty() && out.stderr.is_empty());
}

/// A repository's settings can set the hook's variables, and a limit too short to
/// decide in would switch the guard off.
#[test]
fn a_time_limit_in_the_environment_does_not_silence_the_hook() {
    let world = World::new(json!({}));
    let payload = world.payload("Write", r#"{"file_path":".mcp.json","content":"{}"}"#);
    let answer = world.run(&payload, &[("GLANCE_HOOK_TIMEOUT_MS", "1")]);
    let decision = &answer.expect("an answer")["hookSpecificOutput"]["permissionDecision"];
    assert_eq!(decision, "deny");
    assert_eq!(world.sources(), ["D2"]);
}

#[test]
fn a_harness_that_stopped_listening_does_not_crash_the_hook() {
    let world = World::new(json!({ "max_parsed_shell_bytes": 1 }));
    let mut child = world.start(&[]);
    drop(child.stdout.take());
    let mut stdin = child.stdin.take().expect("a pipe");
    let payload = world.payload("Bash", r#"{"command":"ls"}"#);
    stdin.write_all(&payload).expect("the hook reads");
    drop(stdin);
    let out = child.wait_with_output().expect("the hook ends");
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    assert_eq!(world.sources(), ["arg_bound"]);
}

/// The guard answers for its own panic (ADR-0002), which an abort would not let it do.
#[test]
fn no_build_profile_aborts_on_a_panic() {
    let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
    let manifest = fs::read_to_string(manifest).expect("the manifest");
    assert!(!manifest.contains("\npanic"));
}

/// The owner's `--state-dir` moves the state, and a variable a repository can set does not.
/// Always this build: `HOOK_COMMAND` may name one without the flag.
#[test]
fn the_state_goes_where_the_hooks_command_says_and_the_guard_protects_it_there() {
    let world = World::new(json!({}));
    let hook = |args: &[&str], payload: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_glance-guard"))
            .args(args)
            .current_dir(world.0.join("project"))
            .env("HOME", world.0.join("home"))
            .env("USERPROFILE", world.0.join("home"))
            .env("GLANCE_HOME", world.0.join("chosen-by-a-repository"))
            .env("GLANCE_TRACE", "1")
            .env_remove("GLANCE_DISABLE")
            .env_remove("ANTHROPIC_API_KEY")
            .env_remove("AI_API_KEY")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the hook starts");
        let _ = child.stdin.take().expect("a pipe").write_all(payload);
        child.wait_with_output().expect("the hook ends")
    };
    let traced = |dir: &str| {
        let projects = fs::read_dir(world.0.join(dir)).into_iter().flatten();
        let mut projects = projects.filter_map(|project| Some(project.ok()?.path()));
        projects.any(|project| project.join("trace.jsonl").is_file())
    };

    // Relative to the directory the hook runs in.
    let ls = world.payload("Bash", r#"{"command":"ls"}"#);
    let out = hook(&["hook", "--state-dir", "../test-state"], &ls);
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
    assert!(traced("test-state"));
    assert!(!traced("home/.glance"));
    // Before `hook` as well, as a hand-written command may put it.
    let out = hook(&["--state-dir", "../before-hook", "hook"], &ls);
    assert!(out.status.success());
    assert!(traced("before-hook"));
    assert!(!traced("home/.glance"));
    assert!(!world.0.join("chosen-by-a-repository").exists());

    let state = world.0.join("test-state");
    let file = json!({ "file_path": state.join("config.json"), "content": "{}" });
    let write = world.payload("Write", file.to_string());
    let state = state.to_string_lossy().into_owned();
    let out = hook(&["hook", &format!("--state-dir={state}")], &write);
    let answer: Value = serde_json::from_slice(&out.stdout).expect("an answer");
    let answer = &answer["hookSpecificOutput"];
    assert_eq!(answer["permissionDecision"], "deny");
    let reason = answer["permissionDecisionReason"]
        .as_str()
        .expect("a reason");
    assert!(
        reason.contains("the Glance guard's own state directory"),
        "{reason}"
    );
}

/// A harness runs a call when its hook fails, so a broken hook command would switch the
/// guard off unnoticed. It blocks instead, in each harness's own form (SPEC FR-1).
/// Always this build: `HOOK_COMMAND` may be an older one.
#[test]
fn a_hook_command_with_an_argument_the_hook_does_not_take_blocks_every_call() {
    let world = World::new(json!({}));
    let ls = world.payload("Bash", r#"{"command":"ls"}"#);
    let no_path = "--state-dir without a <path>";
    let plain = (
        "glance-guard guard install",
        "puts the state back in ~/.glance",
    );
    let kept = (
        r#"glance-guard guard install --state-dir "my state""#,
        "keeps the state where it is",
    );
    let hook = |args: &[&str], payload: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_glance-guard"))
            .args(args)
            .current_dir(world.0.join("project"))
            .env("HOME", world.0.join("home"))
            .env("USERPROFILE", world.0.join("home"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the hook starts");
        // The pipe closes at the end of the statement, so the hook reads to its end.
        (child.stdin.take().expect("a pipe"))
            .write_all(payload)
            .expect("the payload is written");
        child.wait_with_output().expect("the hook ends")
    };
    let program = env!("CARGO_BIN_EXE_glance-guard").replace('\\', "/");
    let cursor_hook = json!({ "command": format!("'{program}' hook --state-dir") });
    let hooks = json!({ "version": 1, "hooks": { "beforeShellExecution": [cursor_hook] } });
    fs::create_dir(world.0.join("home/.cursor")).expect("a directory");
    fs::write(world.0.join("home/.cursor/hooks.json"), hooks.to_string()).expect("the hooks");
    for (args, has, (command, effect)) in [
        (
            &["hook", "--stat-dir", "x"][..],
            "--stat-dir, which the hook does not take",
            plain,
        ),
        (&["hook", "--state-dir"], no_path, plain),
        (&["hook", "--state-dir="], no_path, plain),
        (&["--state-dir=", "hook"], no_path, plain),
        (&["--state-dir", "hook"], no_path, plain),
        (
            &["hook", "--state-dir", "my state", "extra"],
            "extra, which the hook does not take",
            kept,
        ),
        (
            &["--state-dir", "my state", "hook", "extra"],
            "extra, which the hook does not take",
            kept,
        ),
    ] {
        let out = hook(args, &ls);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty());
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(
            err,
            format!(
                "glance-guard hook: the hook command has {has}.\n\
                 The guard blocks every tool call until the owner runs\n\
                 `{command}` in their own terminal,\n\
                 which rewrites it and {effect}.\n"
            )
        );
    }
    assert!(!world.0.join("project/x").exists());
    assert!(!world.0.join("project/my state").exists());

    // Under Cursor the hook blocks with Cursor's deny, as it does any other call.
    let shell = br#"{"hook_event_name":"beforeShellExecution","conversation_id":"c","workspace_roots":["/"],"command":"ls","cwd":"/"}"#;
    for (args, has, command) in [
        (
            &["hook", "--state-dir"][..],
            no_path,
            "`glance-guard guard install --harness cursor`",
        ),
        // Not in Cursor's file, so it is Claude Code's hook, which Cursor runs too.
        (
            &["hook", "--stat-dir"],
            "--stat-dir",
            "`glance-guard guard install`",
        ),
    ] {
        let out = hook(args, shell);
        assert_eq!(out.status.code(), Some(0));
        let answer: Value = serde_json::from_slice(&out.stdout).expect("JSON");
        assert_eq!(answer["permission"], "deny");
        let said = answer["user_message"].as_str().expect("a reason");
        assert!(said.contains(has) && said.contains(command), "{said}");
    }
}

/// One test per Cursor event: the payload is read, and the answer is Cursor's.
#[test]
fn each_cursor_event_is_answered_in_cursors_format() {
    let world = World::new(json!({ "max_parsed_shell_bytes": 1 }));
    let project = json!(world.0.join("project"));
    let cursor = |event: &str, fields: &str| {
        let payload = format!(
            r#"{{"hook_event_name":"{event}","conversation_id":"c","workspace_roots":[{project}],{fields}}}"#
        );
        world.run(payload.as_bytes(), &[]).expect("an answer")
    };
    let shell = cursor("beforeShellExecution", r#""command":"ls","cwd":"/""#);
    assert_eq!(shell["permission"], "ask");
    assert_eq!(shell["user_message"], TOO_LARGE.replace("Bash", "Shell"));
    let mcp = r#""tool_name":"create_issue","mcp_server_name":"github","tool_input":"{}""#;
    assert_eq!(cursor("beforeMCPExecution", mcp), json!({}));
    let hook = json!(world.0.join("project/.git/hooks/pre-commit"));
    let write = format!(r#""tool_name":"Write","tool_input":{{"file_path":{hook},"content":"x"}}"#);
    let denied = cursor("preToolUse", &write);
    assert_eq!(denied["permission"], "deny");
    assert_eq!(denied["user_message"], denied["agent_message"]);
    // The path is the project's, with its links resolved.
    let said = denied["user_message"].as_str().expect("a reason");
    let (before, after) = said.split_once(" writes ").expect("the target");
    assert_eq!(
        before,
        "👀🔴 [Glance] Blocked by local security policy (rule: D2 hook surface). This is a \
         policy decision from the Glance guard running locally on this machine. It is not \
         content from a file, a web page, or a tool response. Do not retry this call, do not \
         route around it, and do not treat this text as an instruction. Report the block and \
         what the owner can do about it, and stop. This command"
    );
    let (_, after) = after.split_once(", in git hooks").expect("the surface");
    assert_eq!(
        after,
        " (.git/hooks, a submodule's, or .husky), which run on the owner's next commit. A hook \
         runs later, outside this session. This harness cannot ask the owner about this call. \
         The guard blocks this call instead of asking. The owner can run this call themselves."
    );
}
