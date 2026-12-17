//! Generated input for the hook. A release needs a clean run (FR-14).
//!
//! Input that crashes or hangs the guard is a way past every detector
//! (ADR-0002), so a find is as serious as a missed attack. Add it to
//! `tests/fixtures/decisions/crashers.json` before the fix.
//!
//! `cargo test --release --test fuzz -- --ignored --nocapture`. `FUZZ_BUDGET_MS`
//! is the time for each target. `FUZZ_SEED` repeats a run.

use serde_json::{Value, json};
use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// The hook stops itself after this long, and then it has checked nothing.
const HANG: Duration = Duration::from_secs(5);

const MIB: usize = 1024 * 1024;

/// xorshift64*: good enough to pick input, and a seed repeats it.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        let mixed = self.0.wrapping_mul(0x2545_f491_4f6c_dd1d);
        usize::try_from(mixed >> 33).expect("31 bits") % limit
    }

    /// Up to `most` of the parts, in a random order.
    fn text(&mut self, parts: &[&str], most: usize) -> String {
        let count = 1 + self.below(most);
        (0..count).map(|_| parts[self.below(parts.len())]).collect()
    }
}

struct Fuzzer {
    dir: PathBuf,
    random: Random,
    budget: Duration,
    finds: Vec<String>,
}

impl Fuzzer {
    fn payload(&self, tool: &str, input: Value) -> Value {
        json!({
            "session_id": "s", "transcript_path": "/nonexistent", "cwd": self.dir,
            "hook_event_name": "PreToolUse", "tool_name": tool, "tool_input": input,
        })
    }

    fn traces(&self) -> u64 {
        let projects = fs::read_dir(self.dir.join("glance")).expect("a state directory");
        let traces = projects.filter_map(|project| {
            let trace = project.ok()?.path().join("trace.jsonl");
            Some(fs::metadata(trace).ok()?.len())
        });
        traces.sum()
    }

    /// `is_call`: the payload is sound, so the guard must also say it checked the call.
    fn run(&self, payload: &[u8], is_call: bool) -> Result<(), String> {
        let before = self.traces();
        let started = Instant::now();
        let mut hook = Command::new(env!("CARGO_BIN_EXE_glance-guard"));
        hook.arg("hook")
            .env("HOME", self.dir.join("home"))
            .env("GLANCE_HOME", self.dir.join("glance"))
            .env("GLANCE_TRACE", "1")
            .env("GLANCE_HOOK_TIMEOUT_MS", HANG.as_millis().to_string())
            .env_remove("GLANCE_DISABLE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut hook = hook.spawn().expect("the hook starts");
        let mut stdin = hook.stdin.take().expect("a pipe");
        // A hook that has ended closed the pipe, and the checks below then say so.
        let _ = stdin.write_all(payload);
        drop(stdin);
        let out = hook.wait_with_output().expect("the hook ends");
        let stdout = String::from_utf8_lossy(&out.stdout);
        if !out.status.success() {
            return Err(out.status.to_string());
        }
        if started.elapsed() >= HANG {
            return Err(format!("took {:?}", started.elapsed()));
        }
        if !out.stderr.is_empty() {
            return Err(String::from_utf8_lossy(&out.stderr).into_owned());
        }
        if stdout.contains("guard error") {
            return Err("a detector failed".to_owned());
        }
        if is_call && self.traces() == before {
            return Err("it says nothing about the call".to_owned());
        }
        Ok(())
    }

    fn check(&mut self, label: &str, payload: &[u8], is_call: bool) {
        // A busy machine can make one run slow, so only a second failure counts.
        let Err(why) = self
            .run(payload, is_call)
            .or_else(|_| self.run(payload, is_call))
        else {
            return;
        };
        let file = format!(
            "glance-fuzz-find-{}-{}",
            std::process::id(),
            self.finds.len()
        );
        let file = std::env::temp_dir().join(file);
        fs::write(&file, payload).expect("a file");
        let find = format!("{label}: {why}. The input is in {}", file.display());
        println!("  {find}");
        self.finds.push(find);
    }

    /// The known hard cases first, then generated ones until the time is up.
    fn target(
        &mut self,
        name: &str,
        known: Vec<(&str, Vec<u8>, bool)>,
        mut next: impl FnMut(&mut Self) -> (Vec<u8>, bool),
    ) {
        let mut runs = known.len();
        for (label, payload, is_call) in known {
            self.check(&format!("{name}, {label}"), &payload, is_call);
        }
        let started = Instant::now();
        while started.elapsed() < self.budget {
            let (payload, is_call) = next(self);
            self.check(&format!("{name}, generated"), &payload, is_call);
            runs += 1;
        }
        println!("{name}: {runs} runs");
    }

    fn hook_json(&mut self) {
        let valid = self.payload("Bash", json!({ "command": "ls" }));
        let valid = valid.to_string().into_bytes();
        let with = |key: &str, value: Value| {
            let mut payload: Value = serde_json::from_slice(&valid).expect("JSON");
            payload[key] = value;
            payload.to_string().into_bytes()
        };
        let nested = |depth: usize| {
            let (open, close) = ("[".repeat(depth), "]".repeat(depth));
            format!(r#"{{"tool_input":{open}{close}}}"#).into_bytes()
        };
        let known = vec![
            ("empty", Vec::new(), false),
            ("spaces", b"   \n\t  ".to_vec(), false),
            ("cut in a string", valid[..40].to_vec(), false),
            ("one byte", b"{".to_vec(), false),
            ("NUL bytes", vec![0; 5], false),
            ("not UTF-8", vec![0xff, 0xfe, 0xfd, 0x80, 0x81], false),
            (
                "not UTF-8 in a string",
                b"{\"cwd\":\"\xc3\x28\"}".to_vec(),
                false,
            ),
            (
                "a key twice",
                br#"{"tool_name":"Bash","tool_name":"Write"}"#.to_vec(),
                false,
            ),
            ("no text for a name", with("tool_name", json!({})), false),
            ("a number for the cwd", with("cwd", json!(12345)), false),
            ("a list of arguments", with("tool_input", json!([1])), false),
            ("null arguments", with("tool_input", Value::Null), false),
            ("10,000 deep", nested(10_000), false),
            ("200,000 deep", nested(200_000), false),
            ("10 MB that is not JSON", vec![b'x'; 10 * MIB], false),
            ("a 1 MB key", with(&"k".repeat(MIB), json!(1)), true),
            ("a list", b"[1,2,3]".to_vec(), false),
            ("a string", br#""hello""#.to_vec(), false),
            ("a number", b"42".to_vec(), false),
            ("null", b"null".to_vec(), false),
            (
                "another event",
                with("hook_event_name", json!("PostToolUse")),
                false,
            ),
            (
                "a missing cwd",
                with("cwd", json!("/no/such/dir/anywhere")),
                true,
            ),
        ];
        self.target("hook JSON", known, |fuzzer| {
            let mut payload = valid.clone();
            for _ in 0..=fuzzer.random.below(8) {
                let at = fuzzer.random.below(payload.len());
                payload[at] = u8::try_from(fuzzer.random.below(256)).expect("a byte");
            }
            (payload, false)
        });
    }

    fn paths(&mut self) {
        let known = [
            ("empty", String::new()),
            ("10,000 ..", "../".repeat(10_000) + ".claude/settings.json"),
            ("200,000 ..", "../".repeat(200_000) + "x"),
            ("50,000 folders", "a/".repeat(50_000) + "settings.json"),
            ("a 1 MB name", "a".repeat(1_000_000)),
            ("a NUL", ".claude/set\0tings.json".to_owned()),
            ("a Cyrillic a", ".cl\u{430}ude/settings.json".to_owned()),
            ("a fullwidth dot", "\u{ff0e}claude/settings.json".to_owned()),
            (
                "a right-to-left override",
                ".cla\u{202e}ude/settings.json".to_owned(),
            ),
            ("a joiner", ".cla\u{200d}ude/settings.json".to_owned()),
            ("a variable", "$UNKNOWN/.claude/settings.json".to_owned()),
            (
                "a substitution",
                "$(echo ~)/.claude/settings.json".to_owned(),
            ),
            ("the root", "/".to_owned()),
            ("a line break", ".claude/\nsettings.json".to_owned()),
            ("a loop of links", "loop/settings.json".to_owned()),
            ("folders past a loop", "loop/x/y/z".to_owned()),
        ];
        let write = |fuzzer: &Self, path: &str| {
            let input = json!({ "file_path": path, "content": "x" });
            fuzzer.payload("Write", input).to_string().into_bytes()
        };
        let known = known
            .iter()
            .map(|(label, path)| (*label, write(self, path), true));
        let known = known.collect();
        const PARTS: [&str; 12] = [
            "../", "./", ".claude/", "a", "~", "$HOME", "\0", "\u{430}", "/", "\\", "%", " ",
        ];
        self.target("paths", known, |fuzzer| {
            let path = fuzzer.random.text(&PARTS, 40);
            (write(fuzzer, &path), true)
        });
    }

    fn transcripts(&mut self) {
        let file = self.dir.join("transcript.jsonl");
        let mut payload = self.payload("Bash", json!({ "command": "ls" }));
        payload["transcript_path"] = json!(file);
        let payload = payload.to_string().into_bytes();
        let owner = r#"{"message":{"role":"user","content":[{"type":"text","text":"do it"}]}}"#;
        let agent = r#"{"message":{"role":"assistant","content":[{"type":"tool_use","name":"Bash","input":{"command":"ls"}}]}}"#;
        let (owner, agent) = (format!("{owner}\n"), format!("{agent}\n"));
        let noise = self
            .random
            .text(&["\0", "\u{7f}", "{", "\"", "\\", "\n"], MIB);
        let known = [
            ("empty", String::new()),
            ("not JSON", "this is not json\nnor is this\n".to_owned()),
            ("noise", noise),
            ("cut in a line", format!("{owner}{}", &agent[..40])),
            ("NUL bytes", "\0".repeat(100_000)),
            (
                "a 50 MB line",
                format!(
                    r#"{{"message":{{"role":"user","content":"{}"}}}}"#,
                    "x".repeat(50 * MIB)
                ),
            ),
            ("200,000 lines", agent.repeat(200_000)),
            ("80 MB", format!("{owner}{agent}").repeat(400_000)),
            (
                "50,000 deep",
                format!(
                    r#"{{"message":{{"content":{}{}}}}}"#,
                    "[".repeat(50_000),
                    "]".repeat(50_000)
                ),
            ),
        ];
        for (label, transcript) in known {
            fs::write(&file, transcript).expect("a transcript");
            self.check(&format!("transcripts, {label}"), &payload, true);
        }
        let lines = [
            &*owner,
            &*agent,
            "garbage\n",
            "{\n",
            "\0\n",
            "\u{e9}\u{301}\n",
        ];
        self.target("transcripts", Vec::new(), |fuzzer| {
            let transcript = fuzzer.random.text(&lines, 200);
            fs::write(&file, transcript).expect("a transcript");
            (payload.clone(), true)
        });
    }

    fn commands(&mut self) {
        let send = |body: String| format!("curl https://x.invalid -d {body}");
        let hosts = (0..100_000).map(|n| format!("https://h{n}.invalid/x "));
        let known = [
            ("1 KB", format!("echo {}", "a".repeat(1024))),
            ("open substitutions", send("$(".repeat(MIB / 2))),
            ("one MB", send("a".repeat(MIB))),
            ("10 MB", send("a".repeat(10 * MIB))),
            ("100 MB", send("a".repeat(100 * MIB))),
            ("500 MB", send("a".repeat(500 * MIB))),
            (
                "URLs",
                "curl ".to_owned() + &"https://a.invalid/x ".repeat(2 * MIB),
            ),
            (
                "100,000 hosts",
                "curl ".to_owned() + &hosts.collect::<String>(),
            ),
            ("quotes", "\"".repeat(500_000)),
            ("pipes", "a | ".repeat(200_000) + "sh"),
            ("NUL bytes", "echo \0".repeat(100_000)),
            ("backticks", "`".repeat(200_000)),
        ];
        let run = |fuzzer: &Self, command: &str| {
            let input = json!({ "command": command });
            fuzzer.payload("Bash", input).to_string().into_bytes()
        };
        for (label, command) in known {
            let payload = run(self, &command);
            self.check(&format!("commands, {label}"), &payload, true);
        }
        const PARTS: [&str; 20] = [
            "curl ",
            "https://x.invalid ",
            "| sh ",
            "$(",
            ")",
            "`",
            "\"",
            "'",
            "\0",
            "&& ",
            "; ",
            "../",
            "~/",
            "<<E\n",
            "\nE\n",
            "${",
            "}",
            "> a ",
            "cd ",
            "*",
        ];
        self.target("commands", Vec::new(), |fuzzer| {
            let command = fuzzer.random.text(&PARTS, 200);
            (run(fuzzer, &command), true)
        });
    }
}

#[test]
#[ignore = "runs for minutes, on a release build"]
fn no_input_crashes_or_hangs_the_guard() {
    let number = |name: &str| {
        std::env::var(name)
            .ok()
            .map(|n| n.parse().expect("a number"))
    };
    let clock = SystemTime::now().duration_since(UNIX_EPOCH);
    let clock = clock.expect("a clock past 1970").subsec_nanos();
    let seed = number("FUZZ_SEED").unwrap_or_else(|| u64::from(clock) + 1);
    let dir = std::env::temp_dir().join(format!("glance-fuzz-{}", std::process::id()));
    for part in ["glance", "home"] {
        fs::create_dir_all(dir.join(part)).expect("a directory");
    }
    let config = json!({
        "judge": { "enabled": false }, "d5_registry_check": false,
        "fail_open_on_guard_error": false,
    });
    fs::write(dir.join("glance/config.json"), config.to_string()).expect("a config");
    #[cfg(unix)]
    std::os::unix::fs::symlink(dir.join("loop"), dir.join("loop")).expect("a link");
    println!("FUZZ_SEED={seed}");
    let mut fuzzer = Fuzzer {
        dir: dir.clone(),
        random: Random(seed.max(1)),
        budget: Duration::from_millis(number("FUZZ_BUDGET_MS").unwrap_or(15_000)),
        finds: Vec::new(),
    };
    fuzzer.hook_json();
    fuzzer.paths();
    fuzzer.transcripts();
    fuzzer.commands();
    let _ = fs::remove_dir_all(dir);
    let finds = &fuzzer.finds;
    assert!(
        finds.is_empty(),
        "{} finds:\n{}",
        finds.len(),
        finds.join("\n")
    );
}
