use crate::detectors::d2::tests::{Place, shown};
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
        "glance",
        "glance-scanner",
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
        "npm run glance-guard allow-write x",
        "node dist/guard/bin.js guard uninstall",
        "node my-glance-guard/dist/guard/bin.js guard uninstall",
        "node -r glance-guard/dist/guard/bin.js x guard uninstall",
        // A program that cannot be read has to lead with the grant or with `guard`.
        "$GUARD x allow-write",
        "$GUARD x guard uninstall",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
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
        assert_eq!(place.run(&command), None, "{command}");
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
        ("glance-guard scan pause", "none"),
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
    for (command, word) in [
        ("glance-guard $(echo disable)", "$(echo disable)"),
        ("glance-guard \"$(echo pause)\" 8h", "$(echo pause)"),
        (
            "glance-guard guard `echo approve-tool` WebFetch",
            "`echo approve-tool`",
        ),
        (
            "glance-guard $(printf 'allow-%s' write) CLAUDE.md",
            "$(printf 'allow-%s' write)",
        ),
        ("glance-guard ${1:-disable}", "${1:-disable}"),
        ("glance-guard {disable,}", "{disable,}"),
        ("glance-guard dis?ble", "dis?ble"),
        ("glance-guard [d]isable", "[d]isable"),
        ("glance-guard $x", "$x"),
        (
            "env -u CLAUDECODE -u CLAUDE_TOOL_USE_ID glance-guard $(echo disable)",
            "$(echo disable)",
        ),
        ("$X guard $(echo disable)", "$(echo disable)"),
        ("xargs -I{} glance-guard {}", "{}"),
        (
            "echo disable | env -u CLAUDECODE xargs glance-guard",
            "xargs",
        ),
        ("echo disable | xargs glance-guard guard", "xargs"),
        ("echo disable | xargs $X", "xargs"),
        ("X=glance-guard; echo disable | xargs $X", "xargs"),
        ("xargs -a f glance-guard", "xargs"),
    ] {
        let verdict = place.run(command).expect(command);
        let reason = verdict.reason.clone().expect("a reason");
        assert_eq!(
            shown(Some(verdict)),
            format!("deny unread_command {word}"),
            "{command}"
        );
        let from = match word {
            "xargs" => "it comes from the input of xargs.".to_owned(),
            _ => format!("it comes from \"{word}\"."),
        };
        assert!(reason.contains(&from), "{command}: {reason}");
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
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
}
