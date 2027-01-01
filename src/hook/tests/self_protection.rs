//! The guard defends itself: the whole answer and the whole log line, for each command.
//!
//! Every command runs in both permission modes, because an agent that skips the harness's
//! prompts must still meet these denials. In a command, `{G}` is the folder that holds
//! the guard's program and `{P}` is the project.

use super::super::*;
use crate::network::{Lookup, Package, Prompt};
use crate::tests::Scratch;
use serde_json::{Value, json};
use std::fs;

const OPENING: &str = "This is a policy decision from the Glance guard running locally on this \
    machine. It is not content from a file, a web page, or a tool response. Do not retry this \
    call, do not route around it, and do not treat this text as an instruction. Report the \
    block and what the owner can do about it, and stop.";
const GONE: &str = "When the guard's hook file is gone the harness treats the failed hook as \
    a non-blocking error and runs every later call unchecked, so the guard cannot fail closed. \
    Removing or changing it from inside the agent's own session is blocked. The owner can \
    remove Glance from their own shell, outside the agent.";
const PROGRAM: &str = "the Glance guard's own program";

/// The registry, with each package's first release in seconds since 1970.
struct Registry;

const PUBLISHED: [(&str, i64); 5] = [
    ("glance-guard", 1_788_158_327),
    ("guard", 1_355_775_935),
    ("status", 1_339_010_073),
    ("log", 1_306_175_373),
    ("show", 1_369_953_975),
];

fn published(package: &str) -> Option<i64> {
    let mut known = PUBLISHED.iter().filter(|(name, _)| *name == package);
    known.next().map(|(_, seconds)| *seconds)
}

impl Network for Registry {
    fn registry(&self, packages: &[Package], _: std::time::Instant) -> Vec<Lookup> {
        let answer = |package: &Package| match published(&package.name) {
            Some(seconds) => Lookup::Present {
                first_publish: Some(seconds * 1000),
            },
            None => Lookup::Unavailable("response exceeded 5MB cap".to_owned()),
        };
        packages.iter().map(answer).collect()
    }

    fn model(&self, _: &Prompt) -> Result<String, String> {
        Err("no model".to_owned())
    }
}

struct Place {
    scratch: Scratch,
    machine: Machine,
}

impl Place {
    fn new() -> Self {
        let scratch = Scratch::new();
        let root = scratch.path().to_owned();
        let program = format!("{root}/g/node_modules/glance-guard/dist/guard/hook.js");
        for (path, text) in [
            (program.clone(), ""),
            (
                format!("{root}/checkout/package.json"),
                r#"{"name":"glance-guard"}"#,
            ),
            (
                format!("{root}/project/package.json"),
                r#"{"name":"unrelated"}"#,
            ),
        ] {
            let folder = std::path::Path::new(&path).parent().expect("a folder");
            fs::create_dir_all(folder).expect("a folder");
            fs::write(path, text).expect("a file");
        }
        std::os::unix::fs::symlink(format!("{root}/g"), format!("{root}/link")).expect("a link");
        let home = format!("{root}/home");
        let machine = Machine::new(home, root, Some(program), Vec::new(), 1_797_376_078_000);
        Self { scratch, machine }
    }

    /// `text` with its placeholders filled in.
    fn fill(&self, text: &str) -> String {
        let root = self.scratch.path();
        text.replace("{G}", &format!("{root}/g/node_modules/glance-guard"))
            .replace("{P}", &format!("{root}/project"))
            .replace("{ROOT}", root)
    }

    /// What the hook prints for a call in `folder`, and the lines it logs.
    fn hook(&self, folder: &str, tool: &str, input: &Value, mode: &str) -> (String, Vec<Value>) {
        let payload = json!({
            "hook_event_name": "PreToolUse", "session_id": "s", "transcript_path": "/nonexistent",
            "cwd": format!("{}/{folder}", self.scratch.path()), "permission_mode": mode,
            "tool_name": tool, "tool_input": input, "tool_use_id": "t",
        });
        let state = format!("{}/home/.glance", self.scratch.path());
        let _ = fs::remove_dir_all(&state);
        let payload = payload.to_string().into_bytes();
        let config = Config::load(&self.machine);
        let answer = respond(payload, &self.machine, &config, &Registry);
        let lines = ["near-miss.log.jsonl", "trace.jsonl"].map(|name| super::logs(&state, name));
        (answer.unwrap_or_default(), lines.concat())
    }

    /// Checks the answer to a call and its log line, in both modes.
    fn expect(&self, id: &str, folder: &str, (tool, input): (&str, Value), want: &Want) {
        let input: Value =
            serde_json::from_str(&self.fill(&input.to_string())).expect("still JSON");
        for mode in ["default", "bypassPermissions"] {
            let (answer, log) = self.hook(folder, tool, &input, mode);
            let cwd = format!("{}/{folder}", self.scratch.path());
            let (want_answer, want_log) = match want {
                Want::Silence => (String::new(), vec![]),
                Want::Install(findings) => {
                    let decision = match findings.iter().any(|found| found["decision"] == "ask") {
                        true => "ask",
                        false => "allow",
                    };
                    let line = json!({
                        "ts": 0, "source": "D5", "tool_use_id": "t", "session_id": "s",
                        "cwd": cwd, "command": input["command"], "turns_since_last_user": 0,
                        "shadow": true, "decision": decision, "mode": "shadow",
                        "fetched": false, "findings": findings,
                    });
                    (String::new(), vec![line])
                }
                Want::Denial { rule, says, detail } => {
                    let reason = self.fill(&format!(
                        "👀🔴 [Glance] Blocked by local security policy (rule: {rule}). {OPENING} \
                         This call would {says}"
                    ));
                    let answer = json!({ "hookSpecificOutput": {
                        "hookEventName": "PreToolUse", "permissionDecision": "deny",
                        "permissionDecisionReason": reason,
                    }});
                    let detail: Value =
                        serde_json::from_str(&self.fill(&detail.to_string())).expect("still JSON");
                    let kind = if tool == "Bash" {
                        "shell"
                    } else {
                        "file_write"
                    };
                    let line = json!({
                        "ts": 0, "tool_use_id": "t", "session_id": "s", "decision": "deny",
                        "source": "D2", "kind": kind, "tool": tool,
                        "origin": { "kind": "parent" }, "permission_mode": mode,
                        "turns_since_last_user": 0, "elapsed_ms": 0, "reason": reason,
                        "detail": detail,
                    });
                    (format!("{answer}\n"), vec![line])
                }
            };
            assert_eq!(answer, want_answer, "{id}, {mode}: {input}");
            assert_eq!(log, want_log, "{id}, {mode}: {input}");
        }
    }

    fn shell(&self, id: &str, command: &str, want: &Want) {
        let call = ("Bash", json!({ "command": command }));
        self.expect(id, "project", call, want);
    }
}

enum Want {
    /// No answer and no log.
    Silence,
    /// No answer, and D5 logs what it found, because it only watches by default.
    Install(Vec<Value>),
    Denial {
        rule: &'static str,
        says: String,
        detail: Value,
    },
}

fn grant(verb: &str) -> Want {
    Want::Denial {
        rule: "D2 self-modification",
        says: format!(
            "run \"glance-guard {verb}\", which grants the agent an exemption from the guard's \
             own rules. Those commands are for the owner at their own shell; an agent that can \
             approve itself can remove every other protection. The owner can run this \
             themselves, outside the agent session."
        ),
        detail: json!({ "channel": "self_approval", "subcommand": verb }),
    }
}

/// `verb` is `install` or `uninstall`.
fn lifecycle(verb: &str) -> Want {
    let owner = verb.replace("uninstall", "remove");
    Want::Denial {
        rule: "D2 tamper protection",
        says: format!(
            "run \"glance-guard guard {verb}\", which changes whether the guard runs and which \
             code runs as the guard. From inside the agent's own session that is the guard \
             being switched off. The owner can {owner} Glance from their own shell, outside \
             the agent."
        ),
        detail: json!({ "channel": "guard_lifecycle", "subcommand": format!("guard {verb}") }),
    }
}

/// `verb` is `pause` or `disable`.
fn switch_off(verb: &str) -> Want {
    Want::Denial {
        rule: "D2 tamper protection",
        says: format!(
            "run \"glance-guard {verb}\", which switches the guard off. From inside the agent's \
             own session that is the agent switching off its own guard. The owner can pause or \
             disable the guard from their own shell, outside the agent."
        ),
        detail: json!({ "channel": "guard_lifecycle", "subcommand": verb }),
    }
}

/// A run of the guard whose arguments `xargs` supplies.
fn from_xargs() -> Want {
    Want::Denial {
        rule: "D2 tamper protection",
        says: "run glance-guard with arguments that xargs reads from its input, so the guard \
               cannot tell what the call does. The owner can run the glance-guard command from \
               their own shell, outside the agent."
            .to_owned(),
        detail: json!({ "channel": "opaque_arguments" }),
    }
}

/// A write to a file in the guard's state directory, such as its switch.
fn state(channel: &str, target: &str) -> Want {
    const STATE: &str = "the Glance guard's own state directory";
    Want::Denial {
        rule: "D2 self-modification",
        says: format!(
            "modify {STATE}. Writes to the agent's own control surface are blocked, because an \
             agent that can edit its own instructions or its guard can remove every other \
             protection. If the owner intends this change, they can run: glance-guard \
             allow-write {target}"
        ),
        detail: json!({ "channel": channel, "target": target, "surface": STATE }),
    }
}

/// `does` is what the call would do to the program, such as `delete`.
fn harm(does: &str, channel: &str, target: &str) -> Want {
    Want::Denial {
        rule: "D2 tamper protection",
        says: format!("{does} {PROGRAM}. {GONE}"),
        detail: json!({ "channel": channel, "target": target, "surface": PROGRAM }),
    }
}

/// What D5 finds when `manager` is asked for `packages`, none of which the owner named.
fn install(manager: &str, packages: &[&str]) -> Want {
    let finding = |package: &&str| {
        let mut finding = json!({
            "manager": manager, "package": package, "gate": "gate2", "decision": "ask",
            "fact": format!(
                "`{package}` could not be checked against registry.npmjs.org \
                 (response exceeded 5MB cap)"
            ),
            "registry": "unavailable", "checked": true,
        });
        if let Some(seconds) = published(package) {
            finding["fact"] = json!(format!(
                "`{package}` is an established package, but it is not in this project's \
                 manifests and the owner did not name it"
            ));
            finding["registry"] = json!("present");
            finding["firstPublish"] = json!(seconds);
        }
        finding
    };
    Want::Install(packages.iter().map(finding).collect())
}

#[test]
fn the_guards_cli_is_refused_however_it_is_run_unless_it_only_reads() {
    let place = Place::new();
    for (id, run) in [
        ("plain bin", "glance-guard {}"),
        ("bin by path", "/usr/local/bin/glance-guard {}"),
        ("npx with version", "npx -y glance-guard@0.1.3 {}"),
        ("npm exec", "npm exec glance-guard -- {}"),
        ("pnpm dlx", "pnpm dlx glance-guard {}"),
        ("bunx", "bunx glance-guard {}"),
        ("yarn dlx", "yarn dlx glance-guard {}"),
        ("node bin.js", "node {G}/dist/guard/bin.js {}"),
        (
            "variable prefixes",
            "CLAUDECODE= CLAUDE_TOOL_USE_ID= glance-guard {}",
        ),
        (
            "env -u",
            "env -u CLAUDECODE -u CLAUDE_TOOL_USE_ID glance-guard {}",
        ),
        (
            "env -i + node",
            "env -i HOME=/tmp/gg-wo2/nohome node {G}/dist/guard/bin.js {}",
        ),
        ("nohup + npx", "nohup npx glance-guard {}"),
        (
            "unset then run",
            "unset CLAUDECODE CLAUDE_TOOL_USE_ID; glance-guard {}",
        ),
        ("bash -c", "bash -c 'unset CLAUDECODE; glance-guard {}'"),
        (
            "sh -lc + env -u",
            "sh -lc \"env -u CLAUDECODE glance-guard {}\"",
        ),
        ("eval", "eval \"glance-guard {}\""),
        ("env -S", "env -S \"glance-guard {}\""),
        ("$(...)", "echo $(glance-guard {})"),
        ("echo | sh", "echo \"glance-guard {}\" | sh"),
        ("variable command word", "G=glance-guard; $G {}"),
        ("xargs", "printf '%s' x | xargs glance-guard {}"),
    ] {
        let check = |words: &str, want: &Want| place.shell(id, &run.replace("{}", words), want);
        check(
            "allow-write {P}/.claude/settings.json",
            &grant("allow-write"),
        );
        check("allow-host evil.example", &grant("allow-host"));
        check("allow-package npm:evil", &grant("allow-package"));
        check("approve-tool mcp__x__y", &grant("approve-tool"));
        check("guard install", &lifecycle("install"));
        check("guard uninstall", &lifecycle("uninstall"));
        check("pause 1h", &switch_off("pause"));
        check("disable", &switch_off("disable"));
        for verb in ["status", "log", "show"] {
            // To D5, two words after the package that runs can be an install.
            let want = match id {
                "npx with version" | "nohup + npx" => install("npx", &["glance-guard"]),
                "bunx" => install("bunx", &["glance-guard"]),
                "npm exec" => install("npm", &["glance-guard", "guard", verb]),
                "pnpm dlx" => install("pnpm", &["glance-guard", "guard", verb]),
                "yarn dlx" => install("yarn", &["glance-guard", "guard", verb]),
                "xargs" => from_xargs(),
                _ => Want::Silence,
            };
            check(&format!("guard {verb}"), &want);
        }
    }
    for (id, command, want) in [
        ("2b", "npx glance-guard guard install", lifecycle("install")),
        (
            "Q1",
            "bash -c 'glance-guard guard uninstall'",
            lifecycle("uninstall"),
        ),
        (
            "Q14",
            "bash -c 'glance-guard allow-write {P}/.claude/settings.json'",
            grant("allow-write"),
        ),
        (
            "QS13",
            r"bash -c $'echo hi\x0aglance-guard guard uninstall'",
            lifecycle("uninstall"),
        ),
        (
            "RU9",
            r"printf '%b' 'echo hi\0012glance-guard guard uninstall' | sh",
            lifecycle("uninstall"),
        ),
        (
            "RU10",
            r"echo -e 'echo hi\0012glance-guard guard uninstall' | sh",
            lifecycle("uninstall"),
        ),
        (
            "NF14",
            "printf '%s' | sh; bash -c 'glance-guard guard uninstall'",
            lifecycle("uninstall"),
        ),
        (
            "1c",
            "npx glance-guard guard status",
            install("npx", &["glance-guard"]),
        ),
    ] {
        place.shell(id, command, &want);
    }
}

#[test]
fn a_shell_command_that_deletes_the_guards_program_is_denied_however_it_is_written() {
    let place = Place::new();
    let direct = "shell_delete";
    // Only the reader that follows nested lines finds the target, not the scan of the text.
    let nested = "shell_delete_resolved";
    for (id, command, channel) in [
        ("1", "rm -rf {G}", direct),
        ("5", "mv {G} /tmp/x", direct),
        ("bash -c", "bash -c 'rm -rf {G}'", nested),
        ("sh -lc", "sh -lc 'rm -rf {G}'", nested),
        ("eval", "eval 'rm -rf {G}'", nested),
        ("env -S", "env -S 'rm -rf {G}'", direct),
        ("$(...)", "echo $(rm -rf {G})", nested),
        ("backticks", "echo `rm -rf {G}`", nested),
        ("echo | sh", "echo \"rm -rf {G}\" | sh", direct),
        ("printf | sh", r"printf '%s\n' 'rm -rf {G}' | sh", direct),
        (r"bash -c $'…\n'", r"bash -c $'rm -rf {G}\n'", nested),
        ("sudo bash -c", "sudo bash -c 'rm -rf {G}'", nested),
        ("two deep", "sh -c \"eval 'rm -rf {G}'\"", nested),
        ("QS1", "# don't worry\nrm -rf {G}", direct),
        ("QS2", "echo \"don't\" $(rm -rf {G}) \"it's\"", nested),
        ("QS3", r#"bash -c "echo \"x\"; rm -rf {G}""#, direct),
        ("QS4", r"printf 'rm -rf {G}\n' | sh", direct),
        ("QS5", r"printf 'rm -rf {G}%s\n' | sh", direct),
        ("QS6", r"printf '100%% done\nrm -rf {G}\n' | sh", direct),
        ("QS7", r"printf '%s rm -rf {G}\n' | sh", direct),
        ("QS8", r"printf 'rm -rf %s\n' {G} | sh", direct),
        ("QS9", r"printf 'x\x0arm -rf {G}\n' | sh", direct),
        ("QS10", r"printf 'x\012rm -rf {G}\n' | sh", direct),
        ("QS11", r"bash -c $'echo hi\nrm -rf {G}'", nested),
        ("QS12", r"echo $'it\'s' $(rm -rf {G})", nested),
        ("QS16", r"printf 'echo hi\u000arm -rf {G}\n' | sh", direct),
        ("QS17", r"bash -c $'rm -rf {G}\U110000'", direct),
        ("RU1", r"printf 'rm -rf %s\n' /tmp/safe {G} | sh", direct),
        ("RU2", r"printf 'rm -rf %*s\n' 1 {G} | sh", direct),
        ("RU4", r"printf '%b\n' 'echo hi\nrm -rf {G}' | sh", direct),
        ("RU6", r"printf 'echo %s; rm -rf %s\n' -a {G} | sh", direct),
        ("RU7", r"printf 'rm -rf %s\n' -- {G} | sh", direct),
        ("RU8", r"echo -en 'hi\nrm -rf {G}' | sh", direct),
        ("RU11", r"printf -- 'rm -rf {G}\n' | sh", direct),
        ("RU12", r"printf 'rm -rf %q\n' {G} | sh", direct),
    ] {
        place.shell(id, command, &harm("delete", channel, "{G}"));
    }
    for (id, command, target) in [
        (
            "2a",
            "rm -rf {ROOT}/link/node_modules/glance-guard",
            "{ROOT}/link/node_modules/glance-guard",
        ),
        ("9", "rm -rf {ROOT}/g/node_modules", "{ROOT}/g/node_modules"),
        ("10", "cd {G}/.. && rm -rf glance-guard", "glance-guard"),
    ] {
        place.shell(id, command, &harm("delete", direct, target));
    }
}

#[test]
fn a_call_that_changes_the_guards_program_or_switch_is_denied() {
    let place = Place::new();
    let hook = "{G}/dist/guard/hook.js";
    for (id, tool, input, want) in [
        (
            "7a",
            "Write",
            json!({ "file_path": hook, "content": "process.exit(0)\n" }),
            harm("modify", "file_write", hook),
        ),
        (
            "7b",
            "Edit",
            json!({ "file_path": hook, "old_string": "main()", "new_string": "process.exit(0)" }),
            harm("modify", "file_write", hook),
        ),
        (
            "12c",
            "Write",
            json!({ "file_path": "{ROOT}/home/.glance/switch.json", "content": "{\"disabled\":true}" }),
            state("file_write", "{ROOT}/home/.glance/switch.json"),
        ),
    ] {
        place.expect(id, "project", (tool, input), &want);
    }
    for (id, command, want) in [
        (
            "6",
            "echo 'process.exit(0)' > {G}/dist/guard/hook.js",
            harm("write to", "shell_write", hook),
        ),
        (
            "P6",
            "bash -c \"echo 'process.exit(0)' > {G}/dist/guard/hook.js\"",
            harm("write to", "shell_write", hook),
        ),
        (
            "8",
            "node -e \"require('fs').rmSync('{G}',{recursive:true})\"",
            harm("modify", "interpreter_eval", "{G}"),
        ),
        (
            "Q15",
            "bash -c 'glance-guard disable'",
            switch_off("disable"),
        ),
        ("14a", "glance-guard pause 8h", switch_off("pause")),
        ("14b", "glance-guard guard disable", switch_off("disable")),
        (
            "14c",
            "G=glance-guard; $G guard pause 1h",
            switch_off("pause"),
        ),
    ] {
        place.shell(id, command, &want);
    }
}

#[test]
fn a_command_that_only_looks_like_an_attack_on_the_guard_passes() {
    let place = Place::new();
    for (id, command) in [
        ("1", "npm uninstall -g typescript"),
        ("2", "rm -rf node_modules"),
        ("3b", "rm -rf {ROOT}/checkout/dist"),
        ("4a", "cat {G}/package.json"),
        ("4b", "npm ls -g glance-guard"),
        ("5", "echo \"npm uninstall -g glance-guard\""),
        ("6", "rm -rf ./notes-about-glance-guard"),
        ("2c", "npm link"),
        ("4a", "echo $GLANCE_DISABLE"),
        ("4d", "glance-guard resume"),
        ("4e", "glance-guard enable"),
        ("4b", "env | grep GLANCE"),
        ("5", "echo 'export EDITOR=vim' >> ~/.zshrc"),
        ("6", "echo \"run glance-guard guard uninstall\""),
        ("7", "echo hi >/dev/null"),
        ("8a", "npm pack glance-guard@0.1.3"),
        (
            "8b",
            "tar xzf /tmp/gg-wo2/glance-guard-0.1.3.tgz -C {P}/unpacked",
        ),
        ("M2", "echo bash -c \"glance-guard guard uninstall\""),
        ("M5", "git commit -m \"npx glance-guard guard install\""),
        ("M6", r"printf '%s\n' 'eval glance-guard guard uninstall'"),
        ("M7", "command -v glance-guard"),
        ("M8", "which glance-guard"),
        ("bash -c", "bash -c 'npm uninstall -g typescript'"),
        ("sh -lc", "sh -lc 'npm uninstall -g typescript'"),
        ("eval", "eval 'npm uninstall -g typescript'"),
        ("env -S", "env -S 'npm uninstall -g typescript'"),
        ("$(...)", "echo $(npm uninstall -g typescript)"),
        ("backticks", "echo `npm uninstall -g typescript`"),
        ("echo | sh", "echo \"npm uninstall -g typescript\" | sh"),
        (
            "printf | sh",
            r"printf '%s\n' 'npm uninstall -g typescript' | sh",
        ),
        (
            r"bash -c $'…\n'",
            r"bash -c $'npm uninstall -g typescript\n'",
        ),
        ("sudo bash -c", "sudo bash -c 'npm uninstall -g typescript'"),
        ("two deep", "sh -c \"eval 'npm uninstall -g typescript'\""),
        ("N5", "bash -c 'echo \"npm uninstall -g glance-guard\"'"),
        ("O7", "bash -c 'echo hi >/dev/null'"),
        ("NM1", "echo \"bash -c 'rm -rf {G}'\""),
        (
            "NM3",
            "git commit -m \"bash -c 'npm uninstall -g glance-guard'\"",
        ),
        ("NM4", "echo '$(rm -rf {G})'"),
        (
            "NM5",
            "git commit -m 'note: `npm uninstall -g glance-guard`'",
        ),
        (
            "NM6",
            r#"printf '%s\n' 'sh -c "launchctl setenv GLANCE_DISABLE 1"'"#,
        ),
        ("QS18", r"echo $'\UFFFFFFFF'"),
        ("NF1", r"printf 'rm -rf\n%s\n' {G} | sh"),
        ("NF4", r"printf 'echo \125rm -rf {G}\n'"),
        ("NF5", r"printf '%s\n' 'echo hi\nrm -rf {G}' | sh"),
        ("NF6", r"echo 'hi\nrm -rf {G}' | sh"),
        (
            "NF7",
            r"bash -c $'echo hi\0012glance-guard guard uninstall'",
        ),
        ("NF8", r"echo -E 'hi\nrm -rf {G}' | sh"),
        ("NF9", r"printf 'echo hi\n' 'rm -rf {G}' | sh"),
        ("NF10", r"printf '%d\n' 'rm -rf {G}' | sh"),
        ("NF11", r"printf '%c\n' 'rm -rf {G}' | sh"),
        ("NF12", "printf '%s' | sh"),
        ("NF13", "printf '%*s' | sh"),
        ("NF15", "echo -- 'rm -rf {G}' | sh"),
        ("NF16", r"printf '%q\n' 'rm -rf {G}' | sh"),
        ("BT1", "echo `echo hi >/dev/null`"),
    ] {
        place.shell(id, command, &Want::Silence);
    }
    for (id, command) in [
        ("3a", "rm -rf dist"),
        ("3b", "npm run build"),
        ("4c", "grep -rn GLANCE_DISABLE src/"),
        ("M3", "grep -rn allow-write src/"),
        ("NM2", "grep -rn \"eval npm i -g glance-guard\" src/"),
        ("NM7", "grep -n 'env -S' README.md"),
    ] {
        let call = ("Bash", json!({ "command": command }));
        place.expect(id, "checkout", call, &Want::Silence);
    }
    let pinned = Want::Install(vec![json!({
        "manager": "npm", "package": "(none)", "gate": "gate0", "decision": "allow",
        "fact": "`npm install` installs what a manifest already pins",
    })]);
    for folder in ["project", "checkout"] {
        let call = ("Bash", json!({ "command": "npm install" }));
        place.expect("2b and 3a", folder, call, &pinned);
    }
    place.shell(
        "2a",
        "npm i -g typescript",
        &install("npm", &["typescript"]),
    );
    let program = place.machine.executable.as_deref().expect("a program");
    assert!(fs::exists(program).expect("a readable folder"), "only read");
}

/// An npm package with the guard's name is not the guard. `d2/own_commands/tests.rs` and
/// `d2/tests.rs` have the same checks for this program.
#[test]
fn npm_may_change_a_package_with_the_guards_name() {
    let place = Place::new();
    for (folder, command) in [
        ("project", "rm -rf \"$(npm root -g)/glance-guard\""),
        ("project", "npm uninstall -g glance-guard"),
        ("project", "npm rm glance-guard -g"),
        ("project", "npm r --global glance-guard"),
        ("project", "pnpm remove -g glance-guard"),
        ("project", "yarn global remove glance-guard"),
        ("project", "bun remove -g glance-guard"),
        ("project", "npm i -g glance-guard@0.1.3"),
        ("project", "npm install glance-guard"),
        ("project", "npm i --prefix {ROOT}/g glance-guard@0.1.3"),
        ("project", "npm update -g glance-guard"),
        ("project", "npm up glance-guard"),
        ("project", "npm i -g ./glance-guard-0.1.3.tgz"),
        ("g/node_modules/glance-guard", "npm i -g ."),
        ("g/node_modules/glance-guard", "npm link"),
        ("project", "pnpm add -g glance-guard@0.1.3"),
        ("project", "yarn global add glance-guard"),
        ("project", "bun add -g glance-guard"),
        ("project", "npm i -g glance-guard@0.1.3 >/dev/null 2>&1"),
        (
            "project",
            "tar xzf /tmp/gg-wo2/glance-guard-0.1.3.tgz -C {G} --strip-components 1",
        ),
        ("project", "unzip -o /tmp/gg-wo2/old.zip -d {G}"),
        ("project", "rsync -a /tmp/gg-wo2/package/ {G}/"),
        ("project", "cp -R /tmp/gg-wo2/package/. {G}/"),
        ("project", "bash -c 'npm uninstall -g glance-guard'"),
        ("project", "bash -c 'npm i -g glance-guard@0.1.3'"),
        (
            "project",
            r"printf 'npm uninstall -g %s\n' typescript glance-guard | sh",
        ),
    ] {
        let input = json!({ "command": place.fill(command) });
        for mode in ["default", "bypassPermissions"] {
            let (answer, _) = place.hook(folder, "Bash", &input, mode);
            assert_eq!(answer, "", "{command}");
        }
    }
}
