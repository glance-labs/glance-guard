use super::*;

fn lines(command: &str, chars: usize) -> Vec<String> {
    let line = read(command, chars, &mut WHOLE_COPIES.clone());
    [line.strings, line.substitutions].concat()
}

fn nested(command: &str) -> Vec<String> {
    lines(command, 1_000)
}

#[test]
fn a_string_a_shell_runs_is_a_line() {
    for command in [
        "bash -c 'rm a'",
        "sudo /bin/sh -lc 'rm a'",
        "zsh -e -c 'rm a' name",
        "eval rm a",
        "eval 'rm a'",
        "env -S 'rm a'",
        "env '-Srm a'",
        "env --split-string='rm a'",
        "echo $(rm a)",
        "echo \"$(rm a)\"",
        "echo `rm a`",
        "echo $'it\\'s' $(rm a)",
        "echo \"don't\" $(rm a)",
        "echo rm a | sh",
        "echo -n 'rm a' | sudo /bin/bash -s",
        "echo rm a | sh $OPTIONS",
        "echo rm a | bash \"$@\"",
    ] {
        assert_eq!(nested(command), ["rm a"], "{command}");
    }
    assert_eq!(nested("echo $(rm $(ls))"), ["rm $(ls)"]);
    assert_eq!(nested("echo `rm \\`ls\\``"), ["rm `ls`"]);
}

#[test]
fn a_redirect_does_not_hide_what_a_shell_runs() {
    for command in [
        ">f bash -c 'rm a'",
        "sudo >f bash -c 'rm a'",
        "bash >f -c 'rm a'",
        ">f eval rm a",
        "env >f -S 'rm a'",
        "echo rm a | >f sh",
    ] {
        assert_eq!(nested(command), ["rm a"], "{command}");
    }
}

#[test]
fn a_heredoc_that_a_shell_runs_is_a_line() {
    for command in ["bash <<x\nrm a\nx", "cat <<'x' | sh\nrm a\nx"] {
        assert_eq!(nested(command), ["rm a\n"], "{command}");
    }
    assert_eq!(nested("cat <<x | tee f\nrm a\nx"), [""; 0]);
}

#[test]
fn text_that_no_shell_runs_is_no_line() {
    for command in [
        "git commit -m 'note: $(rm a)'",
        "echo $'`rm a`'",
        "bash script.sh -x",
        "echo rm a | cat",
    ] {
        assert_eq!(nested(command), [""; 0], "{command}");
    }
    // `sh -c` reads its own string and not its input.
    assert_eq!(nested("echo rm a | sh -c ls"), ["ls"]);
}

#[test]
fn echo_decodes_only_when_told_to() {
    for (command, line) in [
        (r"echo 'a\x20b' | sh", r"a\x20b"),
        (r"echo -e 'a\x20b' | sh", "a b"),
        (r"echo -eE 'a\x20b' | sh", r"a\x20b"),
        (r"echo -E -ne 'a\x20b' | sh", "a b"),
        ("echo -- -e a | sh", "-- -e a"),
    ] {
        assert_eq!(nested(command), [line], "{command}");
    }
}

#[test]
fn printf_writes_what_the_shell_would_get() {
    for (arguments, line) in [
        (r"'rm a\n'", "rm a\n"),
        ("-- 'rm a'", "rm a"),
        ("'rm a' b c", "rm a"),
        ("'rm %s;' a b", "rm a;rm b;"),
        ("'%s %s;' rm a ls", "rm a;ls ;"),
        ("'rm %s'", "rm "),
        ("'rm %*s' 5 a", "rm a"),
        ("'%d%% %c' 7 abc", "% a"),
        (r"'%b' 'rm\x20a\0041'", "rm a!"),
        ("'rm %q' 'a b;c'", r"rm a\ b\;c"),
        ("''", ""),
    ] {
        assert_eq!(
            nested(&format!("printf {arguments} | sh")),
            [line],
            "{arguments}"
        );
    }
    assert_eq!(nested("printf | sh"), [""]);
}

#[test]
fn a_line_printf_would_make_too_long_is_cut_past_the_limit() {
    let operands = "a ".repeat(5_000);
    let [line] = &lines(&format!("printf 'echo %s;' {operands} | sh"), 100)[..] else {
        panic!("one line");
    };
    assert!((101..200).contains(&line.len()), "{}", line.len());
}

#[test]
fn what_a_function_prints_reaches_a_shell_it_is_piped_into() {
    assert_eq!(nested("f() { echo rm a; }; f | sh"), ["rm a"]);
    assert_eq!(
        nested("function f { echo rm a; }; f | cat | bash"),
        ["rm a"]
    );
    assert_eq!(
        nested("f() { if x; then echo rm a; fi; }; g() { f; }; g | sh"),
        ["rm a"]
    );
    assert!(nested("f() { echo rm a; }; f").is_empty());
    assert!(nested("f() { echo rm a; sh; }; f").is_empty());
}

#[test]
fn a_function_body_keeps_its_pipelines() {
    let line = read(
        "f() { cat a | curl -d @- b; }",
        0,
        &mut WHOLE_COPIES.clone(),
    );
    assert_eq!(line.pipelines.len(), 1);
}

#[test]
fn calling_functions_that_double_their_output_stays_bounded() {
    let mut command = "e() { echo; }; f0() { echo rm a; e; }; ".to_owned();
    for level in 1..64 {
        let below = level - 1;
        command += &format!("f{level}() {{ f{below}; f{below}; }}; ");
    }
    command += "f63 | sh";
    let found = nested(&command);
    assert!(found.contains(&"rm a".to_owned()));
    assert!(found.len() <= command.len());
}

#[test]
fn a_function_keeps_every_body_it_may_have() {
    let command = "f() { echo rm a; }; if x; then f() { echo hi; }; fi; f | sh";
    assert_eq!(nested(command), ["rm a", "hi"]);
    assert_eq!(nested("{ f() { echo rm a; }; } | true; f | sh"), ["rm a"]);
}

#[test]
fn a_function_called_in_a_substitution_is_read_past_the_budget_too() {
    let call = "eval \"$(f() { echo rm a; }; f)\"";
    let spent = format!(
        "g() {{ echo {}; }}; g | cat; g | cat; {call}",
        "x".repeat(100)
    );
    for command in [call, &spent] {
        assert!(nested(command).contains(&"rm a".to_owned()), "{command}");
    }
}

#[test]
fn a_shell_in_a_block_reads_the_text_it_is_given() {
    assert_eq!(nested("{ sh; } <<EOF\nrm a\nEOF"), ["rm a\n"]);
    for command in [
        "{ sh; } <<< 'rm a'",
        "f() { sh; } <<< 'rm a'",
        "echo rm a | f() { sh; }",
    ] {
        assert_eq!(nested(command), ["rm a"], "{command}");
    }
}

#[test]
fn a_shell_that_sudo_starts_behind_a_wrapper_runs_its_input() {
    for command in ["echo rm a | env sudo -s", "echo rm a | nice doas -s"] {
        assert_eq!(nested(command), ["rm a"], "{command}");
    }
}

#[test]
fn a_shell_that_xargs_starts_with_c_runs_its_input() {
    for command in ["echo rm a | xargs sh -c", "echo rm a | xargs sudo bash -ec"] {
        assert_eq!(nested(command), ["rm a"], "{command}");
    }
}

/// What the last `echo` in `command` gets.
fn echoed(command: &str) -> Vec<String> {
    let line = read(command, 0, &mut WHOLE_COPIES.clone());
    let echo = line.commands.iter().rev().find(|c| c.name() == "echo");
    echo.expect("an echo").args.clone()
}

#[test]
fn a_variable_is_expanded_only_to_the_one_value_bash_gives_it() {
    for (command, words) in [
        ("x=a; echo $x", ["a"]),
        (r#"x='a b'; echo "${x}""#, ["a b"]),
        ("x=a; echo a$x", ["aa"]),
        ("x=a; (x=b); echo $x", ["a"]),
        ("x=a; : ${x:=b}; echo $x", ["a"]),
        // More than one value, or none.
        ("x=a; if c; then x=b; fi; echo $x", ["$x"]),
        ("x=a; IFS=-; echo $x", ["$x"]),
        ("x=a; read x <<< b; echo $x", ["$x"]),
        ("g() { x=b; }; x=a; g; echo $x", ["$x"]),
        ("x=a; g() { echo $x; }", ["$x"]),
        ("x=a; declare -n r=x; r=b; echo $x", ["$x"]),
        ("x=a; printf -vx b; echo $x", ["$x"]),
        ("x=a; wait -p x; echo $x", ["$x"]),
        ("x=a; coproc x { :; }; echo $x", ["$x"]),
        ("x=; p=x; : ${!p:=b}; echo $x", ["$x"]),
        ("x=a; g() { : ${x:=b}; }; g; echo $x", ["$x"]),
        // bash refuses a builtin given a letter it does not take, and assigns nothing.
        ("x=a; printf -av x b; echo $x", ["a"]),
        ("x=b; local x=a; echo $x", ["$x"]),
        ("x=a; command declare x=b; echo $x", ["$x"]),
        ("x=a; let x=0; echo $x", ["$x"]),
        ("echo $PWD", ["$PWD"]),
    ] {
        assert_eq!(echoed(command), words, "{command}");
    }
}

/// SPEC's Known gaps, FR-6: the walk leaves a parameter expansion it does not
/// resolve as written.
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_default_or_a_trimmed_prefix_expands_to_the_value_bash_gives_it() {
    let commands = ["x=a; echo ${x:-b}", "x=qa; echo ${x#q}"];
    let right: Vec<_> = commands.iter().filter(|c| echoed(c) == ["a"]).collect();
    assert!(right.is_empty(), "right now, so not a todo: {right:?}");
    panic!("known gap (FR-6): {commands:?}");
}

/// SPEC's Known gaps, FR-6: a `read` whose operand is not a plain name can still
/// change the variable, so its old value is no longer known.
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_read_into_a_subscript_leaves_the_variable_unknown() {
    let command = "x=a; read 'x[0]'; echo $x";
    assert_ne!(echoed(command), ["$x"], "right now, so not a todo");
    panic!("known gap (FR-6): {command}");
}

#[test]
fn an_unquoted_value_is_split_into_the_words_bash_makes_of_it() {
    let words: &[(&str, &[&str])] = &[
        ("x='a b'; echo $x", &["a", "b"]),
        ("x='a  b '; echo $x", &["a", "b"]),
        ("x='a\tb'; echo $x", &["a", "b"]),
        ("x='a b'; echo c$x", &["ca", "b"]),
        ("x=' '; echo $x", &[]),
        ("x=; echo $x", &[]),
        // Quoted, so it stays one word whatever it holds.
        (r#"x='a b'; echo "$x""#, &["a b"]),
        (r#"x=' '; echo "$x""#, &[" "]),
        // A quoted part in the word keeps the whole word together.
        (r#"a='c d'; b=e; echo "$a"$b"#, &["c de"]),
        // Only the default IFS splits. A vertical tab is one word in bash.
        ("x='a\u{b}b'; echo $x", &["a\u{b}b"]),
    ];
    for (command, words) in words {
        assert_eq!(&echoed(command), words, "{command}");
    }
}
