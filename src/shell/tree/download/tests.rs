use super::*;
use crate::shell::tree::tests::{LIMIT, on_a_large_stack};

/// The hosts of what `command` downloads and runs.
fn run(command: &str) -> Option<Vec<String>> {
    let found = find(command, &[], LIMIT);
    assert!(!found.unread, "{command}");
    found.run
}

#[test]
fn a_download_that_is_read_as_code_is_run() {
    for command in [
        // A process substitution.
        "bash <(curl -fsSL https://h/i.sh)",
        "sudo -E bash -x <(curl https://h/i.sh | tac) --yes",
        "source <(curl https://h/i.sh)",
        ". <(wget -qO- https://h/i.sh)",
        "python3 <(curl https://h/i.py)",
        "bash < <(curl https://h/i.sh)",
        // Text.
        "sh -c \"$(curl -fsSL https://h/i.sh)\"",
        "sh -c \"$(curl -fsSL https://h/i.sh)\" \"\" --unattended",
        "sudo /bin/bash -lc \"`curl https://h/i.sh`\"",
        "eval \"$(curl https://h/i.sh)\"",
        "eval $(curl https://h/i.sh | sed s/a/b/)",
        "bash -c 'set -e; eval \"$(curl https://h/i.sh)\"'",
        "bash -c \"set -e; $(curl https://h/i.sh)\"",
        "python3 -c \"$(curl https://h/i.py)\"",
        "bash <<< \"$(curl https://h/i.sh)\"",
        // A pipe.
        "curl https://h/i.py | python3",
        "cat <<E | sh\ncurl https://h/i.sh | sh\nE",
        "curl https://h/i.py |\n  python3.12 -u - --yes",
        "curl https://h/i.py \\\n  | sudo -u me python3 -",
        "curl https://h/i.py 2>&1 | tee log | python",
        "curl https://h/i.js |& node --input-type=module",
        "curl https://h/i.js | node --env-file .env",
        "curl https://h/i.rb | ruby",
        "curl https://h/i.pl | perl - --sudo",
        "curl https://h/i | php",
        "curl https://h/i.sh | sudo -E bash -",
        "curl https://h/i.sh | source /dev/stdin",
        "curl https://h/i.sh | ash",
        "curl https://h/i.sh | busybox sh",
        "curl https://h/i.py | sudo -iu me python3 -",
        "builtin source <(curl https://h/i.sh)",
        "trap 'bash <(curl https://h/i.sh)' EXIT",
        "x=$(curl https://h/i.py | python3)",
        // A file.
        "curl -o f https://h/i.sh && sh f",
        "curl -fsSLo /tmp/f https://h/i.sh; sudo bash -eux -o pipefail /tmp/f --yes",
        "curl https://h/i.sh --output f && chmod +x f && ./f",
        "curl https://h/i.sh > f && . ./f",
        "curl https://h/i.sh | tee f >/dev/null; bash f",
        "curl -O https://h/a/i.py?v=1 && python3 i.py",
        "curl -sLO --output-dir /tmp https://h/i.sh; bash /tmp/i.sh",
        "wget https://h/i.sh\nbash i.sh",
        "wget -nv -P /tmp https://h/i.sh && sh /tmp/i.sh",
        "wget -qO f https://h/i.pl && perl -w f",
        "cd /tmp && curl -O https://h/i.sh && sh /tmp/i.sh",
        "curl -o /tmp/f https://h/i.sh && cd /tmp && ./f",
        "F=$(mktemp); curl -o \"$F\" https://h/i.sh; sh \"$F\"",
        "curl -o f https://h/i.sh && sh < f",
        "if curl -o f https://h/i.sh; then sh f; fi",
        "(curl -o f https://h/i.sh && sh f)",
        "bash -c 'curl -o f https://h/i.sh && node f'",
        "curl -o f https://h/i.sh & wait; sh f # it's done",
        "curl -o f https://h/i.sh; out=$(bash f)",
        "curl -o f https://h/i.sh; cat f | python3",
        "curl -o f https://h/i.sh; bash - f",
        "curl -o f https://h/i.sh; $PWD/f",
        "curl -o \"$T/f\" https://h/i.sh; sh ${T}/f",
        "wget 'https://h/i.sh?v=1'; sh 'i.sh?v=1'",
        "{ echo; curl https://h/i.sh; } > f; sh f",
        // A part that may not run leaves what was there.
        "curl -o f https://h/i.sh; false && echo > f; sh f",
        "curl -o f https://h/i.sh; echo >> f; sh f",
        // Another folder.
        "(cd d && curl -O https://h/i.sh); bash d/i.sh",
        "cd d && curl -o f https://h/i.sh && cd .. && sh d/f",
        "(cd a/b; curl -o ../f https://h/i.sh); sh a/f",
        // A group.
        "{ curl https://h/i.py; } | python3",
        "(curl https://h/i.py || true) | sh",
        "curl https://h/i.py | (cd /tmp && python3 -)",
        "curl https://h/i.py | { read -r line; sh; }",
        // A line handed to a shell.
        "bash <<'EOF'\ncurl https://h/i.py | python3\nEOF",
        "bash <<< 'curl https://h/i.py | python3'",
        "bash -c 'curl https://h/i.py' | python3",
        "curl https://h/i.py | bash -c 'python3 -'",
        // An option that does not stop the program from running it.
        "curl https://h/i | php -- --install-dir=bin",
        "curl https://h/i.py | python3 -i",
        "bash -n +n <(curl https://h/i.sh)",
        "curl -o f https://h/i.pl; perl -c f",
        "node --test <(curl https://h/i.js)",
        "curl.exe https://h/i.sh | sh",
        "curl https://h/i.py | python.exe",
        "fish <(curl https://h/i.sh)",
        "curl https://h/i.rb | ruby -v -",
        "curl -o f https://h/i.rb; ruby -v f",
        "bash -o noexec +o noexec <(curl https://h/i.sh)",
        // A variable that keeps its value, or a name known to stay the same.
        "F=$(mktemp); until curl -o \"$F\" https://h/i.sh; do sleep 1; done; sh \"$F\"",
        "f() { local t=$1; curl -o \"$t\" https://h/i.sh; sh \"$t\"; }; f x",
        "for f in a b; do curl -O https://h/$f; sh $f; done",
        "curl -o /tmp/f.$$ https://h/i.sh; sh /tmp/f.$$",
        "curl -o f https://h/i.sh; sh \"$(pwd)/f\"",
        "curl -o \"f$i\" https://h/i.sh; ((x y)); sh \"f$i\"",
        // Arithmetic changes only the names it assigns.
        "i=1; curl -o \"f$i\" https://h/i.sh; echo $((i+1)); (( i > 0 )); sh \"f$i\"",
        "f=i.sh; curl -o $f https://h/i.sh; total=$((total+1)); ((n > 0)); bash $f",
        "i=1; curl -o \"f$i\" https://h/i.sh; (( x=1 )); sh \"f$i\"",
        "f=x.sh; curl -o $f https://h/i.sh; for ((i=0; i<5; i++)); do sleep 1; done; sh $f",
        // One of several commands that share a pipe reads it.
        "curl https://h/i.py | while true; do python3; done",
        "curl https://h/i.py | { read -r line; cat; } | python3",
        "curl https://h/i.py | (cd /tmp && cat - > f); python3 /tmp/f",
        "curl https://h/i.py | { gunzip; } | python3",
        "curl https://h/i.py | sudo sh -c 'cat > f'; python3 f",
    ] {
        assert_eq!(run(command), Some(vec!["h".to_owned()]), "{command}");
    }
}

#[test]
fn a_download_that_is_read_as_data_or_kept_is_not_run() {
    for command in [
        "curl https://h/a",
        "diff <(curl https://h/a) <(curl https://h/b)",
        "python3 compare.py <(curl https://h/a)",
        "bash run.sh \"$(curl https://h/a)\"",
        "sh -c \"echo $(curl https://h/a)\"",
        "eval \"$(ssh-agent -s)\"; curl https://h/a",
        "eval \"v=$(curl https://h/a)\"",
        "V=$(curl https://h/a) sh build.sh",
        "echo \"$(curl https://h/a)\"",
        "echo 'bash <(curl https://h/a)'",
        "ls # bash <(curl https://h/a)",
        "python3 -c \"import json; print(json.loads('''$(curl https://h/a)'''))\"",
        "curl https://h/a | python3 -c 'import sys, json; print(json.load(sys.stdin))'",
        "curl https://h/a | python3 -Ic 'print(1)'",
        "curl https://h/a | python3 -m json.tool",
        "curl https://h/a | python3 script.py",
        "curl https://h/a | python3 -W ignore script.py",
        "curl https://h/a | python3 - <<'EOF'\nprint(1)\nEOF",
        "curl https://h/a | python3 <<EOF\nprint(1)\nEOF",
        "curl https://h/a | node -e 'x'",
        "curl https://h/a | node -r ./a --eval='x'",
        "curl https://h/a | node parse.js",
        "curl -o f https://h/a; node --env-file f app.js",
        "curl https://h/a | perl -0777 -ne 'print'",
        "curl https://h/a | perl -lane 'print'",
        "curl https://h/a | perl -MJSON -e 'print'",
        "curl https://h/a | ruby -rjson -e 'puts 1'",
        "curl https://h/a | jq . ; python3",
        "curl -o /dev/null https://h/a | python3",
        "curl https://h/a > f | python3",
        "curl -o f https://h/a",
        "curl -o f https://h/a && chmod +x f",
        "curl -o f https://h/a && python3 parse.py f",
        "curl -o f https://h/a && cat f && sh g",
        "curl -o a/f https://h/a && sh f",
        "sh f && curl -o f https://h/a",
        "wget https://h/data.json && node -e 'x' data.json",
        "curl -H 'A: b' -d 'sh f' https://h/a && sh f",
        "git commit -m \"$(cat <<'EOF'\nuse bash <(curl https://h/a)\nEOF\n)\"",
        // Its syntax is checked, or the interpreter only talks about itself.
        "curl -o f https://h/a && bash -n f",
        "curl -o f https://h/a && node --check f",
        "curl -o f https://h/a && node -c f",
        "curl -o f https://h/a && ruby -wc f",
        "curl -o f https://h/a && php -l f",
        "bash -n <(curl https://h/a)",
        "curl https://h/a | python3 --version",
        "curl https://h/a | python3 -V",
        "curl https://h/a | python3 -h",
        "curl https://h/a | perl -V",
        "curl https://h/a | node --test",
        "curl https://h/a | ruby -v",
        "curl -o f https://h/a; bash -o noexec f",
        // Another file.
        "(cd d && curl -O https://h/a.sh); bash a.sh",
        "pushd /tmp && curl -O https://h/a.sh; popd; ./a.sh",
        "cd /tmp && curl -O https://h/a.sh; cd - && sh a.sh",
        "curl https://h/a | (cd d && tee f); sh f",
        "F=a; curl -o $F https://h/a; F=b; sh $F",
        "for f in a b; do curl -o $f https://h/a; done; for f in c; do sh $f; done",
        "wget --spider https://h/a.sh; sh a.sh",
        "curl https://h/a 2> f; sh f",
        "curl https://h/a > /dev/null; node < /dev/null",
        "g() { curl -o \"$1\" https://h/a; }; r() { sh \"$1\"; }; g a.json; r b.sh",
        "g() { curl -o \"$F\" https://h/a; }; r() { sh \"$F\"; }; F=a g; F=b r",
        "curl -o \"$1\" https://h/a; shift; sh \"$1\"",
        "curl -o \"$1\" https://h/a; set -- b.sh; sh \"$1\"",
        "curl -o \"${1}\" https://h/a; shift; sh \"${1}\"",
        "curl -o \"$F\" https://h/a; mapfile F < b; sh \"$F\"",
        "curl -o \"$F\" https://h/a; printf -v F b; sh \"$F\"",
        "curl -o \"$F\" https://h/a; . ./env; sh \"$F\"",
        "curl -o \"$F\" https://h/a; eval \"$(cat env)\"; sh \"$F\"",
        "curl -o \"f$i\" https://h/a; ((i++)); sh \"f$i\"",
        "F=a.x; curl -o \"${F%.x}\" https://h/a; F=b.x; sh \"${F%.x}\"",
        "curl -o \"$(mktemp)\" https://h/a; sh \"$(mktemp)\"",
        // Another command wrote the file.
        "curl https://h/a | cat t > f; sh f",
        // It was overwritten.
        "curl -o f https://h/a; cat > f <<'EOF'\necho\nEOF\nsh f",
        "curl -o f https://h/a; echo | tee f; sh f",
        "curl -o f https://h/a; cp g f; sh f",
        // No shell runs it.
        "bash <(curl https://h/a",
    ] {
        assert_eq!(run(command), None, "{command}");
    }
}

/// Ends a todo test for FR-15 in SPEC's Known gaps. The label is the panic a todo
/// expects, so a command that already gets `want` fails the test under another one.
fn todo(label: &str, commands: &[&str], want: &Option<Vec<String>>) -> ! {
    let right: Vec<_> = commands.iter().filter(|c| run(c) == *want).collect();
    assert!(right.is_empty(), "right now, so not a todo: {right:?}");
    panic!("{label} (FR-15): {commands:?}");
}

/// A todo for downloads that the guard misses: the right answer is that each is run.
fn missed(commands: &[&str]) -> ! {
    todo("known gap", commands, &Some(vec!["h".to_owned()]))
}

/// A todo for files that the guard stops and that are not the download.
fn stopped(commands: &[&str]) -> ! {
    todo("false positive", commands, &None)
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_download_whose_text_names_the_program_is_run() {
    missed(&[
        "bash \"$(curl https://h/a)\"",
        "until $(curl https://h/a); do sleep 1; done",
        "env $(curl https://h/a) node app.js",
        "curl https://h/a | xargs node",
    ]);
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_download_that_is_unpacked_first_is_run() {
    missed(&["curl -o f https://h/a && tar xzf f && sh install.sh"]);
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_download_that_is_renamed_first_is_run() {
    missed(&["curl -o f https://h/a && mv f g && sh g"]);
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_download_kept_in_a_variable_first_is_run() {
    missed(&["x=$(curl https://h/a); eval \"$x\""]);
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_download_written_into_a_process_substitution_is_run() {
    missed(&["curl https://h/a > >(sh)"]);
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_download_is_followed_from_one_folder_to_another() {
    missed(&["cd d; curl -o f https://h/a; cd -; sh d/f"]);
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_download_whose_name_the_guard_cannot_tell_is_run() {
    missed(&[
        "cat a | xargs -I{} curl -o {} https://h/a; ls *.sh | xargs -I{} sh {}",
        "while read -r f; do wget \"https://h/$f\"; done < a; while read -r f; do sh \"$f\"; done < b",
    ]);
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_download_that_a_loop_or_a_group_passes_on_is_run() {
    missed(&[
        "curl https://h/a | while read -r n; do sed \"s/N/$n/\" t > f; python3 f; done",
        "curl https://h/a | while read -r n; do echo \"echo $n\" > f; bash f; done",
        "curl https://h/a | { read -r v; echo \"V=$v\" > f; }; . ./f",
        "curl https://h/a | (read -r v && echo \"V=$v\" > f); . ./f",
    ]);
}

/// Not a form SPEC names: these pass the download on as a loop or a group does.
#[test]
#[should_panic(expected = "known gap")]
fn todo_a_download_that_a_shell_line_or_xargs_passes_on_is_run() {
    missed(&[
        "curl https://h/a | bash -c 'read -r v; echo \"V=$v\"' > f; . ./f",
        "curl https://h/a | xargs -I{} sed s/V/{}/ t > f; sh f",
    ]);
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_code_joined_to_its_option_is_run() {
    missed(&[
        "node --eval=\"$(curl https://h/a)\"",
        "python3 -c\"$(curl https://h/a)\"",
    ]);
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_download_written_in_two_ways_is_run() {
    missed(&["curl -o ~/f https://h/a; sh $HOME/f"]);
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_download_named_by_a_variable_is_run_past_a_read_or_a_function_definition() {
    missed(&[
        "curl -o \"$F\" https://h/a; read -r x; sh \"$F\"",
        "curl -o \"$F\" https://h/a; g() { :; }; sh \"$F\"",
    ]);
}

#[test]
#[should_panic(expected = "known gap")]
fn todo_a_function_defined_before_the_download_runs_it() {
    missed(&["r() { sh f; }; curl -o f https://h/a; r"]);
}

/// A known false positive, FR-15 in SPEC's Known gaps. `docs/agents/tests.md` says
/// what to do once it is fixed. So are the three after it.
#[test]
#[should_panic(expected = "false positive")]
fn todo_a_file_removed_or_restored_after_the_download_is_not_run() {
    stopped(&[
        "curl -o f https://h/a; rm f; sh f",
        "curl -o f https://h/a && git checkout f && sh f",
    ]);
}

#[test]
#[should_panic(expected = "false positive")]
fn todo_a_file_that_a_program_made_from_the_download_is_not_run() {
    stopped(&["curl https://h/a | wc -l > f; sh f"]);
}

#[test]
#[should_panic(expected = "false positive")]
fn todo_a_file_named_like_a_download_in_another_function_or_branch_is_not_run() {
    stopped(&[
        "g() { curl -o f https://h/a; }; r() { sh f; }; r",
        "case $x in a) curl -o f https://h/a ;; b) sh f ;; esac",
    ]);
}

#[test]
#[should_panic(expected = "false positive")]
fn todo_a_file_whose_name_changes_in_a_function_call_or_through_xargs_is_not_run() {
    stopped(&[
        "g() { F=b; }; F=a; curl -o $F https://h/a; g; sh $F",
        "curl -o % https://h/a; echo b | xargs -I % sh %",
    ]);
}

#[test]
fn only_the_hosts_of_what_is_run_are_named() {
    let hosts = |command| run(command).expect("a run");
    let command = "curl https://docs/a; curl https://h/i.py | python3";
    assert_eq!(hosts(command), ["h"]);
    let both = "bash <(curl https://a/x); curl -o f https://b/y; sh f; sh f";
    assert_eq!(hosts(both), ["a", "b"]);
    assert!(hosts("bash <(curl $URL)").is_empty());
}

#[test]
fn a_file_with_two_downloads_names_both_hosts() {
    let hosts = |command| run(command).expect("a run");
    let added = "curl https://a/x > f; curl https://b/y >> f; sh f";
    assert_eq!(hosts(added), ["a", "b"]);
    let either = "curl -o f https://a/x; false && curl -o f https://b/y; sh f";
    assert_eq!(hosts(either), ["a", "b"]);
    let group = "{ curl https://a/x; curl https://b/y; } | python3";
    assert_eq!(hosts(group), ["a", "b"]);
}

#[test]
fn a_command_past_a_limit_is_unread() {
    on_a_large_stack(|| {
        let download = "bash <(curl https://h/i.sh)";
        let unread = |command: &str, limit| find(command, &[], limit).unread;
        // The limit covers the command and the lines in it together.
        let line = format!("bash -c ': {}'", "a".repeat(150_000));
        assert!(unread(&line, LIMIT));
        assert!(unread(&format!("{}true", "eval ".repeat(6)), LIMIT));
        assert!(unread(&"(".repeat(1_000), LIMIT));
        assert!(unread(&format!("curl{}", "|python3".repeat(2_000)), LIMIT));
        // A larger limit of the owner's reads further.
        let limit = Size {
            chars: 1_000_000,
            ..LIMIT
        };
        let long = format!(": {}; {download}", "a".repeat(300_000));
        let found = find(&long, &[], limit);
        assert_eq!(found.run, Some(vec!["h".to_owned()]));
    });
}

#[test]
fn filler_does_not_hide_a_download() {
    on_a_large_stack(|| {
        let filler = "eval :;".repeat(5_000);
        let command = format!("{filler}bash -c 'bash <(curl https://h/i.sh)'");
        assert_eq!(run(&command), Some(vec!["h".to_owned()]));
        let many: String = (0..4_000)
            .map(|at| format!("curl -o f{at} https://h{at}/;sh f{at};"))
            .collect();
        assert_eq!(run(&many).map(|hosts| hosts.len()), Some(4_000));
        // A long list of hosts that many commands share.
        let urls: String = (0..5_000).map(|at| format!(" https://h{at}/")).collect();
        for part in ["|python3", "|tee f", "|curl x"] {
            let command = format!("curl{urls}{}|python3", part.repeat(900));
            let hosts = run(&command).map(|hosts| hosts.len());
            assert_eq!(hosts, Some(5_000), "{part}");
        }
    });
}

/// Each of these turns quadratic when a reader starts over at every repeat.
#[test]
fn a_huge_command_does_not_hide_the_download_before_it() {
    on_a_large_stack(|| {
        // No shell runs this one, because nothing in it ends.
        find(&"bash <(curl $(`\"'".repeat(300), &[], LIMIT);
        for filler in [
            format!("wget -P {}{}", "d".repeat(40_000), " x".repeat(10_000)),
            "bash -c \"$(curl x)\";".repeat(1_000),
            format!("curl -o {0} x;sh {0}", "$a".repeat(20_000)),
            format!("{{ {} }}|cat", "curl a;".repeat(5_000)),
            format!("bash -{} {}+x", "n".repeat(50_000), "x ".repeat(25_000)),
        ] {
            let found = find(&format!("bash <(curl https://h/i.sh);{filler}"), &[], LIMIT);
            let hosts = found.run.unwrap_or_default();
            let seen = found.unread || hosts.contains(&"h".to_owned());
            assert!(seen, "{}", &filler[..20]);
        }
    });
}

#[test]
fn a_download_reaches_a_shell_that_sudo_starts() {
    for command in [
        "sudo -s <<E\ncurl https://h/i.sh | sh\nE",
        "env sudo -s <<E\ncurl https://h/i.sh | sh\nE",
        "curl https://h/i.sh | sudo -i",
        "curl https://h/i.sh | sudo --login",
        "curl https://h/i.sh | sudo --shell",
        "curl https://h/i.sh | doas -s",
        "curl https://h/i.sh | sudo sudo -s",
        "curl https://h/i.sh | xargs sudo -s",
        "xargs sudo -s <<E\ncurl https://h/i.sh | sh\nE",
    ] {
        assert_eq!(run(command), Some(vec!["h".to_owned()]), "{command}");
    }
}

#[test]
fn xargs_hands_a_download_to_sh_c_as_its_code() {
    for command in [
        "curl https://h/i.sh | xargs sh -c",
        "curl https://h/i.sh | xargs bash -c",
        "curl https://h/i.sh | xargs -n1 bash -ec",
    ] {
        assert_eq!(run(command), Some(vec!["h".to_owned()]), "{command}");
    }
    for command in [
        "curl https://h/i.sh | xargs echo",
        "curl https://h/i.sh | xargs sh -c 'echo \"$@\"' sh",
    ] {
        assert_eq!(run(command), None, "{command}");
    }
}

#[test]
fn a_download_reaches_a_shell_that_reads_a_printed_script() {
    for command in [
        "source <(echo 'curl https://h/i.sh | sh')",
        ". <(printf '%s\\n' true 'curl https://h/i.sh | sh')",
        "bash <(cat <<E\ncurl https://h/i.sh | sh\nE\n)",
        "bash <(echo 'curl https://h/i.sh | sh')",
    ] {
        assert_eq!(run(command), Some(vec!["h".to_owned()]), "{command}");
    }
}

#[test]
fn a_printed_script_that_no_shell_reads_runs_nothing() {
    for command in [
        "python3 <(echo 'curl https://h/i.sh | sh')",
        "diff <(echo 'curl https://h/i.sh | sh') f",
    ] {
        assert_eq!(run(command), None, "{command}");
    }
}

#[test]
fn a_download_that_reaches_no_shell_runs_nothing() {
    for command in [
        "sudo -u me <<E\ncurl https://h/i.sh | sh\nE",
        "curl https://h/i.sh | sudo env -i",
        "curl https://h/i.sh | bash \"$HOME/x.sh\"",
        "curl https://h/i.py | python3 \"$(dirname \"$0\")/x.py\"",
    ] {
        assert_eq!(run(command), None, "{command}");
    }
}

#[test]
fn a_user_named_xargs_still_gets_the_download_as_input() {
    let command = "curl https://h/i.py | sudo -u xargs python3";
    assert_eq!(run(command).expect("a run"), ["h"]);
}

#[test]
fn a_function_that_prints_a_download_is_that_download() {
    for command in [
        "f() { curl -fsSL https://h/i.sh; }; f | sh",
        "f() { wget -qO- https://h/i.sh; }; f | sudo bash",
        "f() { curl -fsSL https://h/i.sh; }; g() { f; }; g | sh",
        "f() { curl -fsSL https://h/i.sh; }; bash <(f)",
        "f() { curl -fsSL https://h/i.sh; }; if x; then f() { :; }; fi; f | sh",
        "f() { curl -fsSL https://h/i.sh; }; ( f() { :; } ); f | sh",
        "f() { curl -fsSL https://h/i.sh; }; f | xargs sh -c",
    ] {
        assert_eq!(run(command), Some(vec!["h".to_owned()]), "{command}");
    }
    for command in [
        "f() { curl -fsSL https://h/i.sh; }; f",
        "f() { curl -fsSL https://h/i.sh; }; ./f | sh",
        "f() { curl -fsSL https://h/i.sh; }; sudo f | sh",
    ] {
        assert_eq!(run(command), None, "{command}");
    }
}
