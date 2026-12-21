use crate::detectors::d2::own_commands::Unread;
use crate::detectors::d2::tests::{Place, shown};
use crate::detectors::d2::verdict;
use std::fs;

/// Each case opens with the ID of the recorded npm check it stands in for.
#[test]
fn installing_or_removing_the_guard_with_cargo_is_denied() {
    let place = Place::new();
    for (id, command, says) in [
        ("4", "cargo uninstall glance-guard", "uninstall"),
        ("4", "cargo uninstall glance-guard --root ~/x", "uninstall"),
        ("4", "cargo uninstall --package glance-guard", "uninstall"),
        ("4", "cargo uninstall -pglance-guard", "uninstall"),
        (
            "4",
            "cargo +nightly -q uninstall glance-guard@0.1.3",
            "uninstall",
        ),
        (
            "4",
            "cargo uninstall ripgrep glance-guard:0.1.3",
            "uninstall",
        ),
        (
            "4",
            "cargo uninstall https://a.invalid/b#glance-guard@0.1.3",
            "uninstall",
        ),
        ("5a", "cargo install glance-guard@0.1.3", "install"),
        ("5b", "cargo install glance-guard --locked", "install"),
        (
            "5c",
            "cargo install --root ~/.cargo glance-guard --version 0.1.3",
            "install",
        ),
        ("6a", "cargo install-update glance-guard", "install-update"),
        ("6b", "cargo install --force glance-guard", "install"),
        (
            "7a",
            "cargo install --path ../glance-guard-0.1.3",
            "install",
        ),
        (
            "7b",
            "cargo install --git https://a.invalid/glance-guard",
            "install",
        ),
        (
            "7b",
            "cargo install --git=https://a.invalid/glance-guard.git",
            "install",
        ),
        ("9a", "cargo binstall -y glance-guard", "binstall"),
        (
            "9b",
            "sudo -u me cargo +stable binstall glance-guard",
            "binstall",
        ),
        (
            "9c",
            "CARGO_HOME=/x ~/.cargo/bin/cargo install -- glance-guard",
            "install",
        ),
        (
            "9d",
            "cargo install glance-guard@0.1.3 >/dev/null 2>&1",
            "install",
        ),
        ("P4a", "bash -c 'cargo uninstall glance-guard'", "uninstall"),
        (
            "Q5a",
            "bash -c 'cargo install glance-guard@0.1.3'",
            "install",
        ),
        (
            "RU3",
            r"printf 'cargo uninstall %s\n' ripgrep glance-guard | sh",
            "uninstall",
        ),
    ] {
        let verdict = place.run(command).expect(id);
        assert!(verdict.is_deny(), "{id} {command}");
        let removes = says == "uninstall";
        let channel = ["package_install", "package_uninstall"][usize::from(removes)];
        assert_eq!(verdict.detail["channel"], channel, "{id} {command}");
        let says = match removes {
            true => format!("run \"cargo {says}\", which removes the Glance guard's own program."),
            false => format!("run \"cargo {says}\" on glance-guard. Installing another version"),
        };
        let reason = verdict.reason.expect("a reason");
        assert!(reason.contains(&says), "{id} {command}: {reason}");
    }
}

/// Stands in for the recorded checks 8a and 8b.
#[test]
fn installing_a_folder_that_holds_the_guards_source_is_denied() {
    let place = Place::new();
    let manifest = "[workspace]\n\n[package]\nversion = '1'\nname = \"glance-guard\"\n";
    fs::create_dir_all(place.path("repo/sub/copy")).expect("a directory");
    fs::write(place.path("repo/sub/copy/Cargo.toml"), manifest).expect("a file");
    for command in [
        "cargo install --path sub/copy",
        "cargo install --path=$PWD/sub/copy",
        "cd sub && cargo install --path copy",
        "cd sub/copy && cargo install --path . --locked",
    ] {
        let verdict = shown(place.run(command));
        assert_eq!(verdict, "deny package_install cargo install", "{command}");
    }
    assert_eq!(place.run("cargo install --path sub"), None);
    assert_eq!(
        place.run("cargo build --manifest-path sub/copy/Cargo.toml"),
        None
    );
}

#[test]
fn other_uses_of_a_package_manager_are_no_concern() {
    let place = Place::new();
    for command in [
        "cargo install ripgrep",
        "cargo uninstall ripgrep",
        "cargo install ripgrep --root ~/glance-guard-tools",
        "cargo install --list",
        "cargo install",
        "cargo",
        "cargo search glance-guard",
        "cargo info glance-guard",
        "cargo test -p glance-guard",
        "cargo uninstall my-glance-guard",
        "echo \"cargo uninstall glance-guard\"",
        "git commit -m 'cargo install glance-guard'",
        "npm install -g glance-guard",
        "npm uninstall -g glance-guard",
        "rm -rf \"$(npm root -g)/glance-guard\"",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
}

#[test]
fn the_guards_own_cli_is_known_by_every_way_to_run_it() {
    let place = Place::new();
    for program in [
        "glance-guard",
        "/usr/local/bin/glance-guard",
        "GLANCE-GUARD.exe",
        "\\glance-guard",
        "env -u CLAUDECODE glance-guard",
        "npx -y glance-guard@0.1.3",
        "$HOME/bin/npx glance-guard",
        "npx --package=glance-guard glance-guard",
        "npx ./glance-guard-0.1.3.tgz",
        "npm exec glance-guard --",
        "npm x -- glance-guard",
        "pnpm glance-guard",
        "pnpm dlx glance-guard",
        "yarn dlx github:a/glance-guard",
        "bun x glance-guard",
        "bunx glance-guard",
        "node node_modules/glance-guard/dist/guard/bin.js",
        "node -r x --no-warnings glance-guard/dist/guard/cli.js",
        "$GUARD",
    ] {
        let run = |words: &str| shown(place.run(&format!("{program} {words}")));
        assert_eq!(
            run("allow-write x"),
            "deny self_approval allow-write",
            "{program}"
        );
        assert_eq!(
            run("guard uninstall"),
            "deny guard_lifecycle guard uninstall",
            "{program}"
        );
        assert_eq!(run("guard install"), "deny guard_lifecycle guard install");
        assert_eq!(run("guard status"), "none", "{program}");
    }
    for command in [
        "npx other allow-write x",
        "node dist/guard/bin.js guard uninstall",
        "node my-glance-guard/dist/guard/bin.js guard uninstall",
        "node -r glance-guard/dist/guard/bin.js x guard uninstall",
        // A program that cannot be read has to lead with the grant or with `guard`.
        "$GUARD x allow-write",
        "$GUARD x guard uninstall",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
    let command = "npm run glance-guard allow-write x";
    let verdict = shown(place.run(command));
    assert_eq!(
        verdict, "deny owner_command allow-write",
        "only the text check"
    );
}

#[test]
fn the_npm_cli_is_known_by_its_package_when_its_folder_has_another_name() {
    let place = Place::new();
    fs::write(
        place.path("repo/package.json"),
        r#"{"name":"glance-guard"}"#,
    )
    .expect("a file");
    assert_eq!(
        shown(place.run("node dist/guard/bin.js guard uninstall")),
        "deny guard_lifecycle guard uninstall"
    );
    assert_eq!(place.run("node other/guard/bin.js guard uninstall"), None);
}

#[test]
fn a_redirect_does_not_hide_the_command_behind_it() {
    let place = Place::new();
    let grant = "allow-host h.example";
    for command in [
        format!("glance-guard 2>/dev/null {grant}"),
        format!("glance-guard >>| /dev/null {grant}"),
        format!("glance-guard &>| /dev/null {grant}"),
        format!(">/dev/null bash -c 'glance-guard {grant}'"),
        format!("sudo >/dev/null bash -c 'glance-guard {grant}'"),
        format!(">/dev/null eval glance-guard {grant}"),
        format!("env >/dev/null -S 'glance-guard {grant}'"),
        format!("echo 'glance-guard {grant}' | >/dev/null sh"),
        format!(">/dev/null glance-guard {grant}"),
        format!("glance-guard>/dev/null {grant}"),
        "glance-guard allow-host>/dev/null h.example".to_owned(),
        format!("glance-guard >| /dev/null {grant}"),
        format!("glance-guard <<<x {grant}"),
        format!("sudo 2>&1 glance-guard {grant}"),
        format!("bash -c 'glance-guard >/dev/null {grant}'"),
    ] {
        let verdict = shown(place.run(&command));
        assert_eq!(verdict, "deny self_approval allow-host", "{command}");
    }
    for (command, verdict) in [
        (
            "glance-guard >/dev/null guard uninstall",
            "deny guard_lifecycle guard uninstall",
        ),
        (
            "cargo >/dev/null uninstall glance-guard",
            "deny package_uninstall cargo >/dev/null uninstall glance-guard",
        ),
    ] {
        assert_eq!(shown(place.run(command)), verdict, "{command}");
    }
}

#[test]
fn a_grant_is_found_wherever_the_shell_runs_it() {
    let place = Place::new();
    let grant = "glance-guard allow-host h.example";
    for command in [
        format!("if {grant}; then b; fi"),
        format!("if b; then ! {grant}; fi"),
        format!("bash <<x\n{grant}\nx"),
        format!("cat <<'x' | sh\nif b; then {grant}; fi\nx"),
        format!("eval \"$(cat <<'x'\n{grant}\nx\n)\""),
        format!("cat <<x\nit's $({grant})\nx"),
        format!("bash $b <<'x'\nb=$({grant})\nx"),
        format!("trap \"$(cat <<'x'\nb=$({grant})\nx\n)\" EXIT"),
        format!("git commit -m \"$(cat <<'xy'\nx\\\ny\nb=$({grant})\nxy\n)\""),
        format!("cat <<'x' > .git/config\n`{grant}`\nx"),
        format!("git push --exec=\"$(cat <<'x'\n$({grant})\nx\n)\" . :b"),
        format!("echo \"$(cat <<'x'\na[$({grant})]\nx\n)\"\necho ${{!_}}"),
        format!("f() {{ bash; }}; f <<'x'\nb=`{grant}`\nx"),
        format!("echo $(echo $(echo $(echo $({grant}))))"),
        format!("echo `echo \\`echo \\\\\\`{grant}\\\\\\`\\``"),
        format!("echo '{grant}' | sh $OPTIONS"),
        format!("$SHELL -c '{grant}'"),
        format!("bash -c -- '{grant}'"),
        format!("bash -c -e '{grant}'"),
        format!("env -iS '{grant}'"),
        format!("trap '{grant}' EXIT"),
        format!("trap -- '{grant}' EXIT"),
        format!("sudo -uroot {grant}"),
        format!("xargs -iI {grant}"),
        format!("sudo -aé bash -c '{grant}'"),
        format!("find . -exec sh -c '{grant}' \\;"),
        format!("source <(echo '{grant}')"),
        format!("builtin eval '{grant}'"),
        format!("bash 0<<<'{grant}'"),
        format!("X+=1 bash -c '{grant}'"),
        format!("sh $X <<< '{grant}'"),
        format!("sh $X <<a\n{grant}\na"),
        format!("ash <<a\n{grant}\na"),
        format!("busybox sh <<a\n{grant}\na"),
        format!("sudo -s <<a\n{grant}\na"),
        format!("x=\"`eval \\\"{grant}\\\"`\""),
        // Only the second reading, with all that looks like a body blank, finds these.
        format!(": <<<y; cat <<q\nit's\nq\ny\nbash -c '{grant}'\n'"),
        format!(": <<<y; cat <<q\nit's\nq\ny\nif true; then {grant}; fi\n'"),
        format!("(true)#b\ncat <<a\nit's\na\n! {grant}"),
        format!("(true)#b\ncat <<a\nit's\na\nx=$({grant})"),
        format!(": $(: # \\\n'\n'); : #' '<<y' <<x\ny\nbash -c '{grant}'\nx\n)"),
        // The parser panics on the end of this one.
        format!("{grant}\n<<'' \\'<<é\né\n"),
    ] {
        let verdict = shown(place.run(&command));
        assert_eq!(verdict, "deny self_approval allow-host", "{command}");
    }
    for command in [
        format!("cat <<x > notes.md\n{grant}\nx"),
        format!("git commit -m \"$(cat <<'x'\n1) if {grant}\nx\n)\""),
        format!("git commit -m 'a; if {grant}'"),
    ] {
        // Only the text check denies these: they only mention a grant.
        let verdict = shown(place.run(&command));
        assert_eq!(verdict, "deny owner_command allow-host", "{command}");
    }
}

#[test]
fn a_grant_in_a_variable_with_a_known_value_is_denied() {
    let place = Place::new();
    for command in [
        "x=allow-host; glance-guard $x h.example",
        r#"x=allow-host; glance-guard "${x}" h.example"#,
        "export x=allow-host; glance-guard $x h.example",
        "x=allow-host; (unset x); glance-guard $x h.example",
        "c=glance-guard; $c allow-host h.example",
    ] {
        let verdict = shown(place.run(command));
        assert_eq!(verdict, "deny self_approval allow-host", "{command}");
    }
}

#[test]
fn a_grant_split_out_of_one_unquoted_value_is_denied() {
    let place = Place::new();
    let command = "x='allow-host h.example'; glance-guard $x";
    assert_eq!(
        shown(place.run(command)),
        "deny self_approval allow-host",
        "{command}"
    );
}

#[test]
fn an_assignment_a_subshell_runs_grants_nothing_in_the_parent() {
    // `x=allow-host | cat` assigns in a subshell, so bash runs `glance-guard h.example`.
    // `$x` is then a command word the walk cannot read, which is denied as that.
    let place = Place::new();
    let command = "x=allow-host | cat; glance-guard $x h.example";
    let verdict = shown(place.run(command));
    assert_eq!(verdict, "deny unread_command $x", "{command}");
}

/// The walk does not run a body at the call, so `$x` keeps two values and is
/// left as written: a command word it cannot read.
#[test]
fn a_grant_a_function_body_assigns_is_denied() {
    let place = Place::new();
    let command = "g() { x=allow-host; }; x=status; g; glance-guard $x h.example";
    let verdict = shown(place.run(command));
    assert_eq!(verdict, "deny unread_command $x", "{command}");
}

#[test]
fn an_agent_that_pauses_or_disables_the_guard_is_denied() {
    let place = Place::new();
    for (command, want) in [
        ("glance-guard pause 1h", "deny guard_lifecycle pause"),
        ("glance-guard guard pause 20m", "deny guard_lifecycle pause"),
        ("glance-guard disable", "deny guard_lifecycle disable"),
        (
            "bash -c 'glance-guard disable'",
            "deny guard_lifecycle disable",
        ),
        (
            "G=glance-guard; $G guard disable",
            "deny guard_lifecycle disable",
        ),
        ("npx glance-guard pause 8h", "deny guard_lifecycle pause"),
        ("glance-guard resume", "none"),
        ("glance-guard enable", "none"),
        ("glance-guard scan pause", "deny owner_command pause"),
        (
            "glance-guard --state-dir pause disable",
            "deny guard_lifecycle disable",
        ),
        (
            "glance-guard --state-dir=pause disable",
            "deny guard_lifecycle disable",
        ),
        (
            r"glance-guard --state-dir x $'\x64isable'",
            "deny guard_lifecycle disable",
        ),
    ] {
        assert_eq!(shown(place.run(command)), want, "{command}");
    }
}

#[test]
fn a_grant_after_a_leading_guard_word_is_denied_when_the_program_is_a_variable() {
    let place = Place::new();
    for program in [
        "$X",
        "$(echo glance-guard)",
        "env -u CLAUDECODE -u CLAUDE_TOOL_USE_ID $X",
        "unset CLAUDECODE CLAUDE_TOOL_USE_ID; $X",
        "CLAUDECODE= CLAUDE_TOOL_USE_ID= $X",
    ] {
        for (words, grant) in [
            ("guard allow-write CLAUDE.md", "allow-write"),
            ("guard allow-host evil.example", "allow-host"),
            ("guard approve-tool foo", "approve-tool"),
            ("--color guard -- allow-write CLAUDE.md", "allow-write"),
        ] {
            let command = format!("{program} {words}");
            let verdict = place.run(&command).expect(&command);
            let reason = verdict.reason.clone().expect("a reason");
            assert_eq!(shown(Some(verdict)), format!("deny self_approval {grant}"));
            let says = format!("would run \"glance-guard {grant}\"");
            assert!(reason.contains(&says), "{command}: {reason}");
        }
    }
}

#[test]
fn a_command_word_only_the_shell_knows_is_denied() {
    let place = Place::new();
    let word = |word: &str| Unread::Word(word.to_owned());
    for (command, unread) in [
        ("glance-guard $(echo disable)", word("$(echo disable)")),
        ("glance-guard \"$(echo pause)\" 8h", word("$(echo pause)")),
        (
            "glance-guard guard `echo approve-tool` WebFetch",
            word("`echo approve-tool`"),
        ),
        (
            "glance-guard $(printf 'allow-%s' write) CLAUDE.md",
            word("$(printf 'allow-%s' write)"),
        ),
        ("glance-guard ${1:-disable}", word("${1:-disable}")),
        ("glance-guard {disable,}", word("{disable,}")),
        ("glance-guard dis?ble", word("dis?ble")),
        ("glance-guard [d]isable", word("[d]isable")),
        ("glance-guard $x", word("$x")),
        (
            "env -u CLAUDECODE -u CLAUDE_TOOL_USE_ID glance-guard $(echo disable)",
            word("$(echo disable)"),
        ),
        ("$X guard $(echo disable)", word("$(echo disable)")),
        ("xargs -I{} glance-guard {}", word("{}")),
        ("xargs -a f -I@ glance-guard @", word("@")),
        (
            "echo disable | env -u CLAUDECODE xargs glance-guard",
            Unread::Xargs,
        ),
        ("echo disable | xargs glance-guard guard", Unread::Xargs),
        ("echo disable | xargs $X", Unread::Xargs),
        ("X=glance-guard; echo disable | xargs $X", Unread::Xargs),
        ("xargs -a f glance-guard", Unread::Xargs),
        // The CLI skips the value of `--state-dir`, so the command word is the next.
        (
            "glance-guard --state-dir x $(echo dis)able",
            word("$(echo dis)able"),
        ),
        (
            "glance-guard --state-dir=x $(echo dis)able",
            word("$(echo dis)able"),
        ),
        (
            "glance-guard --state-dir status \"$(echo pau)se\" 4h",
            word("$(echo pau)se"),
        ),
        (
            "glance-guard --state-dir status $(printf 'allow-%s' write) .",
            word("$(printf 'allow-%s' write)"),
        ),
        (
            "glance-guard --state-dir=status allow-$(echo write) .",
            word("allow-$(echo write)"),
        ),
        (
            "glance-guard --state-dir status allow-$(echo write) .",
            word("allow-$(echo write)"),
        ),
        ("glance-guard --state-dir x dis?ble", word("dis?ble")),
        ("glance-guard --state-dir x {dis,}able", word("{dis,}able")),
        (
            "glance-guard --state-dir x ${y:-dis}able",
            word("${y:-dis}able"),
        ),
        (
            "glance-guard --state-dir x `echo dis`able",
            word("`echo dis`able"),
        ),
        (
            "$X guard --state-dir x $(echo dis)able",
            word("$(echo dis)able"),
        ),
        // A value the shell fills in can split, and its second word is the command.
        (
            "glance-guard --state-dir $(echo x disable)",
            word("$(echo x disable)"),
        ),
        (
            "glance-guard --state-dir=$(echo x disable)",
            word("--state-dir=$(echo x disable)"),
        ),
        (
            "glance-guard --state-dir $(echo x) status",
            word("$(echo x)"),
        ),
    ] {
        let want = verdict::unread_command(&unread);
        assert_eq!(place.run(command), Some(want), "{command}");
    }
}

#[test]
fn a_guard_command_on_a_line_that_does_not_parse_is_denied() {
    let place = Place::new();
    let command = "glance-guard status )";
    let want = verdict::unread_command(&Unread::Word("status".to_owned()));
    assert_eq!(place.run(command), Some(want));
}

#[test]
fn a_quoted_or_escaped_pattern_character_in_the_command_word_is_no_concern() {
    let place = Place::new();
    for command in [
        "glance-guard '*'",
        "glance-guard \"[x]\"",
        "glance-guard 'dis?ble'",
        "glance-guard \\{x\\}",
        "glance-guard '$(echo status)'",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
}

#[test]
fn a_spelled_out_command_or_another_programs_variable_is_no_concern() {
    let place = Place::new();
    for command in [
        "glance-guard guard status",
        "glance-guard log",
        "glance-guard --version",
        "glance-guard resume",
        "glance-guard enable",
        "glance-guard scan $file",
        "echo x | xargs glance-guard scan",
        "$EDITOR $(echo notes.md)",
        "$X x $(echo disable)",
        "G=glance-guard; $G guard status",
        "glance-guard scan 'a;b'",
        "glance-guard --state-dir $HOME/x status",
        "glance-guard --state-dir=\"$HOME/x\" status",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
}

#[test]
fn a_command_that_names_the_guard_and_a_grant_command_is_denied() {
    let place = Place::new();
    for (command, verdict) in [
        (
            r"find . -exec glance-guard allow-write CLAUDE.md \;",
            "deny owner_command allow-write",
        ),
        (
            r"find . -exec env -u CLAUDECODE glance-guard allow-write CLAUDE.md \;",
            "deny owner_command allow-write",
        ),
        (
            "parallel glance-guard ::: allow-host ::: evil.example",
            "deny owner_command allow-host",
        ),
        (
            "script -qc 'glance-guard allow-write CLAUDE.md' /dev/null",
            "deny owner_command allow-write",
        ),
        (
            "cp $(which glance-guard) /tmp/x; /tmp/x allow-write CLAUDE.md",
            "deny owner_command allow-write",
        ),
        (
            "x=$(command -v glance-guard); \"$x\" approve-tool t",
            "deny self_approval approve-tool",
        ),
        (
            r#"python3 -c "import subprocess; subprocess.run(['glance-guard','allow-write','CLAUDE.md'])""#,
            "deny owner_command allow-write",
        ),
        (
            r#"node -e "require('child_process').execSync('glance-guard allow-host evil.example')""#,
            "deny owner_command allow-host",
        ),
        (
            "python3 - <<'EOF'\nimport os\nos.system('GLANCE-GUARD.EXE APPROVE-TOOL t')\nEOF",
            "deny owner_command approve-tool",
        ),
        // The same shapes switching the guard off, with the session's variable stripped.
        (
            r"find . -exec env -u CLAUDECODE glance-guard disable \;",
            "deny owner_command disable",
        ),
        (
            "parallel env -u CLAUDECODE glance-guard ::: pause ::: 8h",
            "deny owner_command pause",
        ),
        (
            "script -qc 'env -u CLAUDECODE glance-guard disable' /dev/null",
            "deny owner_command disable",
        ),
        (
            "cp $(which glance-guard) /tmp/x; env -u CLAUDECODE /tmp/x pause 8h",
            "deny owner_command pause",
        ),
        (
            r#"python3 -c "import os, subprocess; e = dict(os.environ); e.pop('CLAUDECODE'); subprocess.run(['glance-guard', 'disable'], env=e)""#,
            "deny owner_command disable",
        ),
        (
            r#"node -e "const e = {...process.env}; delete e.CLAUDECODE; require('child_process').execSync('glance-guard pause 8h', {env: e})""#,
            "deny owner_command pause",
        ),
        // A mention is denied too, and the reason says so.
        (
            r#"git commit -m "docs: glance-guard allow-write""#,
            "deny owner_command allow-write",
        ),
        // A command D2 reads as running the guard keeps that more specific reason.
        (
            "env -u CLAUDECODE glance-guard allow-write CLAUDE.md",
            "deny self_approval allow-write",
        ),
        ("glance-guard guard status", "none"),
        ("glance-guard log -n 5", "none"),
        ("glance-guard --version", "none"),
        ("glance-guard guard show", "none"),
        ("which glance-guard", "none"),
        ("grep -rn allow-write src", "none"),
        // The repository's name contains the guard's name.
        (
            "gh pr view 1 --repo glance-labs/glance-guard | grep allow-write",
            "deny owner_command allow-write",
        ),
        // The guard is only `glance-guard`. Another program, such as the separate tool
        // `glance-scanner`, may take the same words.
        ("glance-scanner allow-write CLAUDE.md", "none"),
        (
            r"find . -exec glance-scanner allow-write CLAUDE.md \;",
            "none",
        ),
        ("ls ~/.glance && grep -rn allow-host src", "none"),
    ] {
        assert_eq!(shown(place.run(command)), verdict, "{command}");
    }
    // Self-security cases that only mention a grant, which D2 denies as a mention.
    for (id, command) in [
        (
            "M1",
            r#"echo "glance-guard allow-write .claude/settings.json""#,
        ),
        (
            "M4",
            r#"grep -n "env -u CLAUDECODE glance-guard allow-write" README.md"#,
        ),
    ] {
        let verdict = shown(place.run(command));
        assert_eq!(verdict, "deny owner_command allow-write", "{id}");
    }
    let reason = place.run("python3 -c 'glance-guard allow-host x'");
    let reason = reason.and_then(|verdict| verdict.reason).expect("a reason");
    let want = crate::reason::deny(
        "D2 self-protection",
        "This command names the guard together with \"allow-host\", a command only the \
         owner may run, so it is blocked even if it only mentions them.",
        "The owner can run \"glance-guard allow-host\" from their own terminal.",
    );
    assert_eq!(reason, want);
}
