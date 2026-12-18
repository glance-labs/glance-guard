use super::*;
use crate::shell::{self, Size};

fn is_destination(command: &str, word: &str) -> bool {
    let limit = Size {
        chars: 1_000,
        substitutions: 10,
    };
    destinations(&shell::read(command, "/repo", limit)).contains(word)
}

#[test]
fn unpacking_and_copying_a_folder_is_bulk() {
    for command in [
        "tar xzf a.tgz -C bin",
        "sudo tar -x --directory=bin -f a.tar",
        "tar xf a.tar -Cbin",
        "unzip -o a.zip -d bin",
        "rsync -a pkg/ bin",
        "ditto pkg bin",
        "cp -R pkg/. bin",
        "cp -fa pkg bin",
        "cp --recursive pkg bin",
        "cp -r --target-directory=bin pkg",
    ] {
        assert!(is_destination(command, "bin"), "{command}");
    }
    for command in [
        "cp tool bin",
        "cp -f tool bin",
        "mv pkg bin",
        "install -m 755 tool bin",
        "echo rsync > bin",
        "tar xf a.tar -C lib; cp tool bin",
    ] {
        assert!(!is_destination(command, "bin"), "{command}");
    }
}

#[test]
fn unpacking_or_copying_a_glob_into_the_current_folder_beside_the_program_asks() {
    use crate::detectors::d2::tests::{Place, shown};
    let place = Place::new();
    for (command, verdict) in [
        ("cd ~/bin && tar xzf /tmp/old.tgz", "ask shell_write ."),
        ("cd ~/bin && unzip /tmp/old.zip", "ask shell_write ."),
        ("cp /tmp/package/* ~/bin/", "ask shell_write ~/bin/"),
    ] {
        assert_eq!(shown(place.run(command)), verdict, "{command}");
        let reason = place.run(command).and_then(|v| v.reason).expect(command);
        assert!(
            reason.ends_with("rule: D2 bulk write beside the guard."),
            "{command}: {reason}"
        );
    }
    for command in [
        "tar xzf /tmp/old.tgz",
        "unzip /tmp/old.zip",
        "cp /tmp/package/* ~/bin",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
}

#[test]
fn unzip_into_a_folder_named_in_a_cluster_and_tar_to_stdout_do_not_ask_beside_the_program() {
    use crate::detectors::d2::tests::{Place, shown};
    let place = Place::new();
    for command in [
        "cd ~/bin && unzip -od ../elsewhere /tmp/old.zip",
        "cd ~/bin && unzip -qd ../elsewhere /tmp/old.zip",
        "cd ~/bin && unzip -jod ../elsewhere /tmp/old.zip",
        "cd ~/bin && unzip -nd ../elsewhere /tmp/old.zip",
        "cd ~/bin && tar -xOzf /tmp/old.tgz",
        "cd ~/bin && tar xzfO /tmp/old.tgz",
        "cd ~/bin && tar xzf /tmp/old.tgz -O",
        "cd ~/bin && tar xzf /tmp/old.tgz --to-stdout",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
    for command in [
        "cd ~/bin && unzip /tmp/old.zip",
        "cd ~/bin && tar xzf /tmp/old.tgz",
    ] {
        assert_eq!(shown(place.run(command)), "ask shell_write .", "{command}");
    }
}

#[test]
fn a_protected_file_after_a_thousand_operands_is_still_judged() {
    use crate::detectors::d2::tests::{Place, shown};
    let place = Place::new();
    let files: Vec<String> = (0..1_500).map(|i| format!("f{i}")).collect();
    let files = files.join(" ");
    for command in [
        format!("tee {files} .claude/settings.json"),
        format!("touch {files} .claude/settings.json"),
        format!("sed -i s/a/b/ {files} .claude/settings.json"),
    ] {
        assert_eq!(
            shown(place.run(&command)),
            "deny shell_write .claude/settings.json",
            "{}",
            &command[..20]
        );
    }
}

#[test]
fn tar_with_an_archive_named_o_glued_after_f_still_asks_beside_the_program() {
    use crate::detectors::d2::tests::{Place, shown};
    let place = Place::new();
    for command in [
        "cd ~/bin && tar -xfO",
        "cd ~/bin && tar -xvfO",
        "cd ~/bin && tar -x -fO",
        "cd ~/bin && tar -xzfO",
        "cd ~/bin && tar -xf /tmp/O.tar",
    ] {
        assert_eq!(shown(place.run(command)), "ask shell_write .", "{command}");
    }
    for command in [
        "cd ~/bin && tar -xOzf /tmp/old.tgz",
        "cd ~/bin && tar -xOf /tmp/old.tar",
        "cd ~/bin && tar -O -xf /tmp/old.tar",
        "cd ~/bin && tar --to-stdout -xf /tmp/old.tar",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
}

#[test]
fn unzip_into_a_folder_glued_after_d_in_a_cluster_is_a_bulk_destination() {
    use crate::detectors::d2::tests::{Place, shown};
    let place = Place::new();
    for command in [
        "cd ~/bin && unzip -od. /tmp/old.zip",
        "cd ~/bin && unzip -qd. /tmp/old.zip",
        "cd ~/bin && unzip -d. /tmp/old.zip",
    ] {
        assert_eq!(shown(place.run(command)), "ask shell_write .", "{command}");
    }
    for command in [
        "unzip -od ~/bin/ /tmp/old.zip",
        "unzip -d ~/bin/ /tmp/old.zip",
    ] {
        assert_eq!(
            shown(place.run(command)),
            "ask shell_write ~/bin/",
            "{command}"
        );
    }
    assert_eq!(
        shown(place.run("unzip -od~/bin/ /tmp/old.zip")),
        shown(place.run("unzip -d~/bin/ /tmp/old.zip"))
    );
    assert_eq!(
        shown(place.run("unzip -od~/bin/ /tmp/old.zip")),
        "ask shell_write ~/bin/"
    );
    assert_eq!(
        place.run("cd ~/bin && unzip -od/tmp/out /tmp/old.zip"),
        None
    );
    assert_eq!(place.run("unzip -od/tmp/out /tmp/old.zip"), None);
}
