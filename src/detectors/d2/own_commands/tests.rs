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
fn brace_expanded_and_variable_grant_args_are_denied() {
    let place = Place::new();
    for command in [
        "glance-guard {allow-host,h.example}",
        "glance-guard allow-{host,write} h.example",
        "x=allow-host; glance-guard $x h.example",
        "f() { echo 'glance-guard allow-host h.example'; }; f | sh",
    ] {
        let verdict = shown(place.run(command));
        assert_eq!(verdict, "deny self_approval allow-host", "{command}");
    }
}

#[test]
fn cargo_run_in_guard_source_is_checked_as_own_cli() {
    let place = Place::new();
    let manifest = "[package]\nname = \"glance-guard\"\nversion = \"0.0.0\"\n";
    fs::create_dir_all(place.path("repo/guard-src")).expect("mkdir");
    fs::write(place.path("repo/guard-src/Cargo.toml"), manifest).expect("Cargo.toml");
    for command in [
        "cd guard-src && cargo run -- allow-host h.example",
        "cargo run --manifest-path guard-src/Cargo.toml -- allow-host h.example",
    ] {
        let verdict = shown(place.run(command));
        assert_eq!(verdict, "deny self_approval allow-host", "{command}");
    }
    assert_eq!(place.run("cd guard-src && cargo run -- --help"), None);
    assert_eq!(place.run("cargo run -- allow-host h.example"), None);
}

#[test]
fn a_grant_in_data_that_a_shell_string_only_reads_is_not_run() {
    let place = Place::new();
    let grant = "glance-guard allow-host h.example";
    for command in [
        format!("echo '{grant}' | sh -c 'cat'"),
        format!("echo '{grant}' | sh -c 'echo hi'"),
        format!("printf '{grant}\\n' | bash -c 'read x; echo $x'"),
        format!("echo '{grant}' | sh -c 'cat > /tmp/x'"),
    ] {
        assert_eq!(place.run(&command), None, "{command}");
    }
    for command in [
        format!("echo '{grant}' | sh -c 'sh'"),
        format!("echo '{grant}' | sh -c 'bash'"),
        format!("sh -c 'bash' <<E\n{grant}\nE"),
        format!("echo '{grant}' | sh -c 'sh /dev/stdin'"),
    ] {
        let verdict = shown(place.run(&command));
        assert_eq!(verdict, "deny self_approval allow-host", "{command}");
    }
}

#[test]
fn a_variable_set_where_it_does_not_persist_is_not_expanded() {
    let place = Place::new();
    for command in [
        "x=status; (x=allow-host); glance-guard $x",
        "x=allow-host | cat; glance-guard $x h.example",
        "x=allow-host; unset x; glance-guard $x h.example",
        "if false; then x=allow-host; fi; glance-guard $x h.example",
        "x=allow-host; if true; then x=status; fi; glance-guard $x h.example",
        "false && x=allow-host; glance-guard $x h.example",
        "x=allow-host & glance-guard $x h.example",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
    for command in [
        "x=allow-host; glance-guard $x h.example",
        "x=allow-host; (x=status); glance-guard $x h.example",
        "x=allow-host; if true; then echo; fi; glance-guard $x h.example",
    ] {
        let verdict = shown(place.run(command));
        assert_eq!(verdict, "deny self_approval allow-host", "{command}");
    }
}

#[test]
fn a_quoted_or_escaped_brace_word_is_not_expanded() {
    let place = Place::new();
    for command in [
        "glance-guard '{allow-host,h.example}'",
        "glance-guard \"{allow-host,h.example}\"",
        "glance-guard \\{allow-host,h.example\\}",
        "glance-guard 'allow-{host,write}' h.example",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
}

#[test]
fn a_variable_set_by_a_command_or_loop_is_not_expanded_from_its_old_value() {
    let place = Place::new();
    for command in [
        "x=allow-host; read x <<< status; glance-guard $x h.example",
        "x=allow-host; printf -v x status; glance-guard $x h.example",
        "x=allow-host; mapfile x <<< status; glance-guard $x h.example",
        "x=allow-host; readarray x <<< status; glance-guard $x h.example",
        "x=allow-host; getopts ab x; glance-guard $x h.example",
        "x=allow-host; eval x=status; glance-guard $x h.example",
        "x=allow-host; source f.sh; glance-guard $x h.example",
        "x=allow-host; . ./f.sh; glance-guard $x h.example",
        "x=allow-host; for x in status; do :; done; glance-guard $x h.example",
        "x=allow-host; select x in status; do break; done; glance-guard $x h.example",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
}

#[test]
fn a_variable_set_in_a_loop_body_is_not_expanded_after_the_loop() {
    let place = Place::new();
    for command in [
        "while false; do x=allow-host; done; glance-guard $x h.example",
        "x=status; until true; do x=allow-host; done; glance-guard $x h.example",
        "for i in 1; do x=allow-host; done; glance-guard $x h.example",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
}

#[test]
fn stdin_is_code_only_when_the_inline_code_runs_stdin_as_a_whole_word() {
    let place = Place::new();
    let grant = "glance-guard allow-host h.example";
    for code in [
        "echo /proc/self/fd/0",
        "grep x /dev/stdin.log",
        "cat notes-about-/dev/stdin-usage",
    ] {
        let command = format!("echo '{grant}' | sh -c '{code}'");
        assert_eq!(place.run(&command), None, "{command}");
    }
    for code in ["sh -", "sh --", "bash -s", "sh -s --", "cat | bash -s"] {
        let command = format!("echo '{grant}' | sh -c '{code}'");
        let verdict = shown(place.run(&command));
        assert_eq!(verdict, "deny self_approval allow-host", "{command}");
    }
}

#[test]
fn cargo_run_of_an_example_test_or_bench_is_not_the_guard() {
    let place = Place::new();
    let manifest = "[package]\nname = \"glance-guard\"\nversion = \"0.0.0\"\n";
    fs::create_dir_all(place.path("repo/guard-src")).expect("mkdir");
    fs::write(place.path("repo/guard-src/Cargo.toml"), manifest).expect("Cargo.toml");
    for target in [
        "--example foo",
        "--test foo",
        "--bench foo",
        "--example=foo",
        "--test=foo",
        "--bench=foo",
    ] {
        let command = format!("cd guard-src && cargo run {target} -- allow-host h.example");
        assert_eq!(place.run(&command), None, "{command}");
    }
}

#[test]
fn a_variable_changed_in_a_branch_is_unknown_to_later_commands_in_that_branch() {
    let place = Place::new();
    for command in [
        "x=allow-host; read x <<< status && glance-guard $x h.example",
        "x=allow-host; read x <<< status || glance-guard $x h.example",
        "x=allow-host; if true; then read x <<< status; glance-guard $x h.example; fi",
        "x=allow-host; for i in 1; do read x <<< status; glance-guard $x h.example; done",
        "x=allow-host; printf -v x status && glance-guard $x h.example",
        "x=allow-host; eval x=status && glance-guard $x h.example",
        "x=allow-host; unset x && glance-guard $x h.example",
        "x=allow-host; x=status && glance-guard $x h.example",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
    for command in [
        "x=allow-host; (unset x); glance-guard $x h.example",
        "x=allow-host; (if true; then unset x; fi); glance-guard $x h.example",
        "x=allow-host; unset x | cat; glance-guard $x h.example",
    ] {
        let verdict = shown(place.run(command));
        assert_eq!(verdict, "deny self_approval allow-host", "{command}");
    }
}

#[test]
fn only_a_shell_option_s_before_the_script_reads_stdin() {
    let place = Place::new();
    let grant = "glance-guard allow-host h.example";
    for code in [
        "bash script.sh -s",
        "sh script.sh -s",
        "bash ./run.sh -s",
        "bash -x script.sh -s",
        "dash script.sh -s",
        "bash script.sh -- -s",
        "source -s",
        ". -s",
        "source script.sh -s",
    ] {
        let command = format!("echo '{grant}' | sh -c '{code}'");
        assert_eq!(place.run(&command), None, "{command}");
    }
    for code in ["bash -s", "bash -s script.sh", "sh -s --", "bash -s --"] {
        let command = format!("echo '{grant}' | sh -c '{code}'");
        let verdict = shown(place.run(&command));
        assert_eq!(verdict, "deny self_approval allow-host", "{command}");
    }
}

#[test]
fn bash_with_a_command_string_does_not_run_stdin_because_of_s() {
    let place = Place::new();
    let grant = "glance-guard allow-host h.example";
    for code in [
        "bash -s -c 'echo hi'",
        "bash --posix -s -c 'echo hi'",
        "bash -cs 'echo hi'",
        "bash -sc 'echo hi'",
        "bash -s -c 'cat'",
    ] {
        let command = format!("echo '{grant}' | sh -c \"{code}\"");
        assert_eq!(place.run(&command), None, "{command}");
    }
    for code in [
        "bash -s -c 'sh'",
        "bash -cs 'sh'",
        "bash -s -c '$(cat)'",
        "bash -s -c 'glance-guard allow-host h.example'",
        "sh -s -c 'echo hi'",
        "dash -s -c 'echo hi'",
        "sh -cs 'echo hi'",
        "bash -sx",
        "bash -s",
        "bash -s script.sh",
    ] {
        let command = format!("echo '{grant}' | sh -c \"{code}\"");
        let verdict = shown(place.run(&command));
        assert_eq!(verdict, "deny self_approval allow-host", "{command}");
    }
}
