use super::*;
use crate::call::{CallKind, Decision};
use crate::detectors::d2::tests::{Place, shown};
use serde_json::json;
use std::fs;

#[test]
fn the_running_program_and_every_folder_above_it_cannot_be_taken_away() {
    let place = Place::new();
    for command in [
        "rm ~/bin/glance-guard",
        "rm -rf ~/bin",
        "rm -rf ~",
        "rm -rf ../home",
        "cd ~ && rm -rf bin",
        "mv ~/bin /tmp/x",
        "rm ~/bin/*",
        "rm -f ~/b?n/glance-[a-h]uard",
        "D=~/bin; rm -rf $D",
        "rm \"$(brew --prefix)/bin/glance-guard\"",
        "echo > ~/bin/glance-guard",
        "cp evil ~/bin/glance-guard",
        "cp glance-guard ~/bin/",
        "node -e \"fs.rmSync('../home/bin')\"",
        "node -e \"fs.rmSync('../home', {recursive: true})\"",
        "node -e \"const d = '../home/bin'; fs.rmSync(d)\"",
        "python -c \"open('../home/bin/glance-guard', 'w')\"",
    ] {
        let verdict = place.run(command).expect(command);
        assert!(verdict.is_deny(), "{command}");
        let reason = verdict.reason.expect("a reason");
        assert!(
            reason.contains("the Glance guard's own program. When"),
            "{command}: {reason}"
        );
    }
    for command in [
        "rm ~/bin/other",
        "rm ~/bin/*.bak",
        "rm -rf ~/bin2",
        "echo x > ~/bin/other",
        "cat ~/bin/glance-guard",
        "node -e \"fs.rmSync(path.join('../home', 'a'))\"",
        "python -c \"open('a', 'w').write('../home/bin')\"",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
}

/// Stands in for the recorded checks 13a to 13d.
#[test]
fn unpacking_or_copying_a_folder_beside_the_program_asks() {
    let place = Place::new();
    for command in [
        "tar xzf /tmp/old.tgz -C ~/bin --strip-components 1",
        "unzip -o /tmp/old.zip -d ~/bin",
        "rsync -a /tmp/package/ ~/bin/",
        "cp -R /tmp/package/. ~/bin/",
        "D=~/bin; tar xzf /tmp/old.tgz -C $D",
        "cd ~/bin && cp -R /tmp/package/. .",
    ] {
        let verdict = place.run(command).expect(command);
        assert_eq!(verdict.decision, Decision::Ask, "{command}");
        let reason = verdict.reason.expect("a reason");
        assert!(
            reason.contains(", the folder that holds the Glance guard's own program. One of them")
                && reason.ends_with("rule: D2 bulk write beside the guard."),
            "{reason}"
        );
    }
    for command in [
        "cp tool ~/bin/",
        "cp tool ~/bin/tool2",
        "install -m 755 tool ~/bin",
        "cp -R /tmp/package ~/bin/package",
        "tar xzf /tmp/old.tgz -C ~",
        "tar czf /tmp/new.tgz -C ~/bin .",
        "unzip -l a.zip -d ~/bin",
    ] {
        assert_eq!(place.run(command), None, "{command}");
    }
}

#[test]
fn an_exemption_takes_one_path_off_the_surface() {
    let place = Place::new();
    let command = "echo x > .claude/../.mcp.json; tar x -C ~/bin";
    let args = || json!({ "command": command });
    let run = |excused: &[&str]| {
        place.ask(CallKind::Shell, args(), |case| {
            let mut project = Project::new(&place.machine, &case.call.cwd);
            for path in excused {
                let path = place.path(path);
                project.allow_write_path(&path).expect("a saved grant");
            }
            shown(crate::detectors::d2::check(&Case::new(
                case.call,
                case.config,
                &project,
            )))
        })
    };
    assert_eq!(run(&[]), "deny shell_write .claude/../.mcp.json");
    assert_eq!(run(&["repo/.mcp.json"]), "ask shell_write ~/bin");
    assert_eq!(run(&["home/bin"]), "none");
}

#[test]
fn the_remedy_names_the_file_only_when_one_place_is_possible() {
    let place = Place::new();
    let root = if cfg!(windows) {
        "may land in C:"
    } else {
        "may land in /"
    };
    let remedy = |command: &str| {
        let reason = place.run(command).and_then(|verdict| verdict.reason);
        let reason = reason.expect("a verdict");
        match reason.split_once("glance-guard allow-write ") {
            Some((_, path)) => path.to_owned(),
            None if reason.contains(root) => "places".to_owned(),
            None if reason.contains("cannot determine") => "unknown".to_owned(),
            None => "code".to_owned(),
        }
    };
    let file = place.path("repo/.mcp.json");
    // A shell would take the backslashes out of one that is not quoted.
    let file = if cfg!(windows) {
        format!("'{file}'")
    } else {
        file
    };
    assert_eq!(remedy("echo x > .mcp.json"), file);
    assert_eq!(remedy("cd a; echo x > .mcp.json"), "places");
    assert_eq!(remedy("cd $X; echo x > .mcp.json"), "unknown");
    assert_eq!(remedy(&format!("cd $X; echo x > {file}")), file);
    assert_eq!(remedy("python -c \"open('.mcp.json', 'w')\""), file);
    assert_eq!(
        remedy("python -c \"os.chdir('a'); open('.mcp.json', 'w')\""),
        "code"
    );
}

/// A known false positive. ADR-0013 asks only for a hook git could run, and a React hook is
/// not one. When this fails with "did not panic", remove `should_panic`.
#[test]
#[should_panic(expected = "false positive")]
fn todo_deleting_a_react_hook_does_not_ask() {
    let place = Place::new();
    assert_eq!(
        place.run("rm src/hooks/a.ts"),
        None,
        "false positive: git cannot run a .ts hook"
    );
}

#[test]
fn a_word_with_unknown_parts_is_judged_by_what_it_can_become() {
    let place = Place::new();
    fs::create_dir_all(place.path("repo/.claude/commands")).expect("a directory");
    let why = |command: &str| {
        let verdict = place.run(command);
        verdict.map(|verdict| {
            verdict.detail["why"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
    };
    for (command, says) in [
        (
            "echo x > .mc*.json",
            "a glob in the path can match .mcp.json",
        ),
        (
            "echo x | tee $X",
            "an unquoted expansion can split into several file names",
        ),
        (
            "echo x > .claude/commands/\"$X.txt\"",
            "its file name is unknown, and it lands in ",
        ),
        (
            "echo x > \"$X\"/.mcp.json",
            ".mcp.json is a control surface, whatever ",
        ),
        (
            "tee ~/bin/glance*",
            "a glob in the path can match the Glance guard's own program",
        ),
    ] {
        let why = why(command).expect(command);
        assert!(why.starts_with(says), "{command}: {why}");
    }
    for command in [
        "echo x > out-*.txt",
        "echo x > \"out/$X.txt\"",
        "tee ~/bin/other*",
    ] {
        assert_eq!(why(command), None, "{command}");
    }
}

#[test]
fn a_judge_out_of_work_resolves_nothing_more() {
    let place = Place::new();
    place.ask(CallKind::Shell, json!({}), |case| {
        let judge = Judge::new(case);
        assert!(judge.hit(".mcp.json", &judge.cwd.dirs).is_some());
        assert!(!judge.is_spent());
        judge.work.set(10);
        assert!(judge.hit(".mcp.json", &judge.cwd.dirs).is_none());
        assert!(judge.is_spent());
    });
}

#[test]
fn a_quote_is_cut_once_and_reads_as_the_whole_text_would() {
    let text = format!("  echo\n{}", "é ".repeat(5_000));
    let whole = crate::reason::ask("r", "a", "b", &text);
    let place = Place::new();
    place.ask(CallKind::Shell, json!({}), |case| {
        let secrets = case.project.secrets(case.config);
        let quote = Quote::new(&*text);
        assert_eq!(
            crate::reason::ask("r", "a", "b", quote.text(secrets)),
            whole
        );
    });
}
