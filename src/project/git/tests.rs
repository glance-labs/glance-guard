use super::*;
use crate::project::tests::machine;
use crate::tests::Scratch;

#[test]
fn every_remote_is_listed() {
    let scratch = Scratch::new();
    let dir = scratch.path();
    let machine = machine(&scratch);
    // The guard's own limit is too short for `git` on a busy machine.
    let limit = Duration::from_secs(60);
    let git = |args: &[&str]| run(&mut git(&machine, dir, args), limit).expect("git runs");
    git(&["init", "--quiet", "--initial-branch=main"]);
    git(&["remote", "add", "origin", "https://git.example/a.git"]);
    assert!(
        remotes(&machine, dir)
            .expect("a remote")
            .contains("https://git.example/a.git")
    );
}

#[test]
fn a_directory_that_is_missing_is_no_answer() {
    assert_eq!(remotes(&machine(&Scratch::new()), "/nowhere/at/all"), None);
}

#[cfg(unix)]
mod limits {
    use super::*;

    /// Long enough for a busy machine.
    const LIMIT: Duration = Duration::from_secs(60);

    fn sh(script: &str, limit: Duration) -> Option<String> {
        run(Command::new("/bin/sh").args(["-c", script]), limit)
    }

    #[test]
    fn a_child_that_outlives_the_limit_is_killed() {
        let scratch = Scratch::new();
        let pid = format!("{}/pid", scratch.path());
        for script in ["exec sleep 60", "exec >&-; exec sleep 60"] {
            let script = format!("echo $$ > '{pid}'; {script}");
            assert_eq!(sh(&script, Duration::from_millis(500)), None);
            let pid = std::fs::read_to_string(&pid).expect("it started");
            let alive = sh(&format!("kill -0 {pid}"), LIMIT);
            assert_eq!(alive, None, "{script}");
        }
    }

    #[test]
    fn a_failure_too_much_output_or_no_time_is_no_answer() {
        assert_eq!(sh("echo out", LIMIT).as_deref(), Some("out\n"));
        assert_eq!(sh("echo out", Duration::ZERO), None, "no time left");
        assert_eq!(sh("echo out; exit 1", LIMIT), None);
        assert_eq!(sh("yes", LIMIT), None);
    }
}
