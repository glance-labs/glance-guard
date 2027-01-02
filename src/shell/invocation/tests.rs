use super::*;

fn invocation(line: &str) -> Invocation {
    Invocation::new(line.split(' ').map(str::to_owned).collect())
}

#[test]
fn the_program_is_found_behind_assignments_and_wrappers() {
    for (line, name, args) in [
        ("rm a", "rm", "a"),
        ("A=1 B=2 rm a", "rm", "a"),
        ("sudo -u root rm a", "rm", "a"),
        ("env -u X A=1 /bin/rm a", "rm", "a"),
        ("/usr/bin/env -- rm a", "rm", "a"),
        ("timeout -k 1 5 nice -n 5 rm a", "rm", "a"),
        ("\\sudo \\rm a", "rm", "a"),
        ("xargs -n 1 rm a", "rm", "a"),
        ("sshpass -p x -P word: -v scp a", "scp", "a"),
        ("sshpass -f pw -d 3 ssh a", "ssh", "a"),
        ("sshpass -ePW ssh a", "ssh", "a"),
        ("watch -n 5 -s d -q 3 rm a", "rm", "a"),
        ("watch -bfn 5 rm a", "rm", "a"),
        // It looks a name up, and runs nothing.
        ("command -v rm", "command", "-v rm"),
        ("command -p rm a", "rm", "a"),
        ("sudo -u", "", ""),
        ("A=1", "", ""),
    ] {
        let found = invocation(line);
        assert_eq!(
            (found.name(), &*found.args.join(" ")),
            (name, args),
            "{line}"
        );
    }
    assert_eq!(invocation("env A=1 B").before, ["env", "A=1"]);
}

#[test]
fn arguments_end_at_the_first_redirect() {
    for line in [
        "tee a >b c",
        "tee a 2>&1",
        "tee a &>> b",
        "tee a < b",
        "tee a | b",
    ] {
        assert_eq!(invocation(line).args, ["a"], "{line}");
    }
}

#[test]
fn a_value_glued_to_an_option_is_not_the_program() {
    for (line, program) in [
        ("sudo -iu me bash", "bash"),
        ("sudo -uroot bash", "bash"),
        ("sudo -ubot bash", "bash"),
        ("xargs -Id bash", "bash"),
        ("env -uSHELLP bash", "bash"),
        ("sudo -é bash", "bash"),
        ("sudo -aé bash", "bash"),
        ("xargs -iI bash", "bash"),
        ("xargs -eI bash", "bash"),
        ("xargs -lI bash", "bash"),
        ("xargs -I{} bash", "bash"),
        ("xargs -Jn bash", "bash"),
        ("xargs -Rn bash", "bash"),
        ("sudo -Ru bash", "bash"),
        ("sudo -cu bash", "bash"),
        ("doas -au bash", "bash"),
        // `-d` takes `n` as its value, so `5` is what runs.
        ("watch -dn 5 bash", "5"),
    ] {
        assert_eq!(invocation(line).program, program, "{line}");
    }
}

#[test]
fn long_and_extended_wrapper_options_skip_their_values() {
    for (line, name, args) in [
        ("sudo --user root rm a", "rm", "a"),
        ("sudo --group wheel rm a", "rm", "a"),
        ("sudo --prompt pw: rm a", "rm", "a"),
        ("sudo --close-from 3 rm a", "rm", "a"),
        ("sudo --chdir /tmp rm a", "rm", "a"),
        ("sudo --host box rm a", "rm", "a"),
        ("sudo --role r rm a", "rm", "a"),
        ("sudo --type t rm a", "rm", "a"),
        ("sudo --other-user bob rm a", "rm", "a"),
        ("sudo --command-timeout 5 rm a", "rm", "a"),
        ("sudo --chroot /mnt rm a", "rm", "a"),
        ("sudo -R /mnt rm a", "rm", "a"),
        ("xargs -J {} rm {}", "rm", "{}"),
        ("doas -a style rm a", "rm", "a"),
        ("env -a name rm a", "rm", "a"),
        ("time -pv rm a", "rm", "a"),
        ("time -f %e -o log rm a", "rm", "a"),
        ("time --format %e --output log rm a", "rm", "a"),
        ("time -af %e rm a", "rm", "a"),
    ] {
        let found = invocation(line);
        assert_eq!(
            (found.name(), &*found.args.join(" ")),
            (name, args),
            "{line}"
        );
    }
}

#[test]
fn only_an_option_of_sudo_or_doas_itself_starts_a_shell() {
    let starts = |line: &str| invocation(line).starts_a_shell;
    for line in [
        "sudo -s",
        "sudo -Hiu root",
        "sudo -u root -s",
        "sudo --user root --shell",
        "sudo --login",
        "env sudo -i",
        "sudo sudo -s",
        "doas -u root -s",
        "sudo -Ns",
        "sudo -Xs",
    ] {
        assert!(starts(line), "{line}");
    }
    for line in [
        "sudo",
        "sudo -l",
        "sudo -usis",
        "sudo -ui",
        "sudo -hs",
        "sudo env -i",
        "env -u sudo -i",
        "doas -i",
        "sudo -s env",
        "sudo -s xargs",
    ] {
        assert!(!starts(line), "{line}");
    }
}

#[test]
fn a_shell_behind_xargs_reads_its_input_as_code_only_when_c_lacks_it() {
    let starts = |line: &str| invocation(line).starts_a_shell;
    for line in ["xargs sh -c", "xargs -n1 bash -ec", "xargs sudo sh -c"] {
        assert!(starts(line), "{line}");
    }
    for line in [
        "xargs sh",
        "xargs sh -c id",
        "xargs echo -c",
        "sh -c",
        "sudo -s ls",
    ] {
        assert!(!starts(line), "{line}");
    }
}

#[test]
fn sudos_n_takes_no_value() {
    assert_eq!(invocation("sudo -Nu root sh").name(), "sh");
}

#[test]
fn xargs_runs_the_program_after_any_option_that_takes_a_value() {
    for line in [
        "xargs -R 1 npm i",
        "xargs -S 255 -I {} npm i",
        "xargs --max-args 1 npm i",
        "xargs --max-procs 4 --max-chars 99 npm i",
        "xargs --delimiter , --arg-file f npm i",
        "xargs --process-slot-var N npm i",
        "xargs --max-args=1 npm i",
    ] {
        let found = invocation(line);
        assert_eq!((found.name(), found.from_xargs), ("npm", true), "{line}");
    }
}
