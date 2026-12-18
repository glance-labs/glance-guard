use crate::shell::tree::tests::{LIMIT, on_a_large_stack};
use crate::shell::tree::{Budget, read};

fn writes(command: &str) -> Vec<String> {
    let reading = read(command, "/repo", &mut Budget::new(LIMIT));
    assert!(
        !reading.unread.iter().any(|unread| unread.evaluates),
        "{command}: {:?}",
        reading.unread
    );
    reading
        .writes
        .iter()
        .map(|found| found.text.clone())
        .collect()
}

#[test]
fn comment_after_paren_is_blanked_without_hiding_following_commands() {
    assert_eq!(writes("(true)# <<EOF\ntee out.txt\nEOF"), ["out.txt"]);
    assert_eq!(
        writes("(echo ok)# not a heredoc <<EOF\ntee out.txt"),
        ["out.txt"]
    );
}

fn targets(command: &str) -> (Vec<String>, Vec<String>) {
    let reading = read(command, "/repo", &mut Budget::new(LIMIT));
    let texts = |found: &[crate::shell::tree::Found]| {
        found
            .iter()
            .map(|found| found.text.clone())
            .collect::<Vec<_>>()
    };
    (texts(&reading.writes), texts(&reading.deletes))
}

#[test]
fn a_timed_command_writes_what_it_writes_untimed() {
    for (timed, untimed) in [
        (
            "time tee .claude/settings.json",
            "tee .claude/settings.json",
        ),
        (
            "time -p tee .claude/settings.json",
            "tee .claude/settings.json",
        ),
        ("time tee AGENTS.md", "tee AGENTS.md"),
        ("time -p tee AGENTS.md", "tee AGENTS.md"),
        (
            "time -- tee .claude/settings.json",
            "tee .claude/settings.json",
        ),
        (
            "time -p -- tee .claude/settings.json",
            "tee .claude/settings.json",
        ),
        ("time -- tee AGENTS.md", "tee AGENTS.md"),
        (
            "time -- rm .claude/settings.json",
            "rm .claude/settings.json",
        ),
        ("time -- ! tee AGENTS.md", "tee AGENTS.md"),
        ("time -- A=1 tee AGENTS.md", "A=1 tee AGENTS.md"),
        ("time -- tee AGENTS.md | cat", "tee AGENTS.md | cat"),
        (
            "time cp x .claude/settings.json",
            "cp x .claude/settings.json",
        ),
        (
            "time -p rm .claude/settings.json",
            "rm .claude/settings.json",
        ),
        ("time sed -i s/a/b/ AGENTS.md", "sed -i s/a/b/ AGENTS.md"),
        ("time -p mv x AGENTS.md", "mv x AGENTS.md"),
        (
            "time -p ! tee .claude/settings.json",
            "tee .claude/settings.json",
        ),
        (
            "time -p > out.txt tee .claude/settings.json",
            "> out.txt tee .claude/settings.json",
        ),
        (
            "time -p tee .claude/settings.json | cat",
            "tee .claude/settings.json | cat",
        ),
        (
            "echo x | time tee .claude/settings.json",
            "echo x | tee .claude/settings.json",
        ),
        (
            "time -p sudo tee .claude/settings.json",
            "sudo tee .claude/settings.json",
        ),
    ] {
        assert_ne!(targets(untimed), (vec![], vec![]), "{untimed}");
        assert_eq!(targets(timed), targets(untimed), "{timed}");
    }
}

/// Neither bash nor zsh takes these words as options of the `time` keyword, so
/// each is the command to run, which does not exist.
#[test]
fn a_word_the_time_keyword_does_not_take_is_not_skipped() {
    for command in [
        "time -pv tee .claude/settings.json",
        "time -v tee .claude/settings.json",
        "time -pp tee .claude/settings.json",
        "time -p -p tee .claude/settings.json",
        "time -f %e -o log tee .claude/settings.json",
        "time --output=log tee AGENTS.md",
        "time --format %e tee AGENTS.md",
        "time -- -- tee .claude/settings.json",
        "time -pv rm .claude/settings.json",
        "time '--' tee .claude/settings.json",
        "time \"--\" tee .claude/settings.json",
        "time \\-- tee .claude/settings.json",
        "time > out.txt -- tee AGENTS.md",
        "time 2> err.txt -- tee .claude/settings.json",
        "time A=1 -- tee .claude/settings.json",
        "time ! -- tee .claude/settings.json",
    ] {
        let (writes, deletes) = targets(command);
        for target in writes.iter().chain(&deletes) {
            assert!(
                !["AGENTS.md", ".claude/settings.json"].contains(&target.as_str()),
                "{command}: {target}"
            );
        }
    }
}

#[test]
fn an_unterminated_heredoc_full_of_expansions_is_bounded() {
    on_a_large_stack(|| {
        let body = "${".repeat(30_000);
        let heredoc_cmd = format!("cat <<EOF\n{body}");
        let res = read(&heredoc_cmd, "/repo", &mut Budget::new(LIMIT));
        assert!(
            !res.unread.is_empty(),
            "heredoc with 30k ${{ must escalate as unread"
        );

        let plain_heredoc = format!("cat <<EOF\n{}", "x".repeat(60_000));
        let _ = read(&plain_heredoc, "/repo", &mut Budget::new(LIMIT));
    });
}

#[test]
fn a_long_heredoc_of_ordinary_code_is_still_read() {
    on_a_large_stack(|| {
        let body = "print(foo(bar(1)))\n".repeat(340);
        let command = format!("python3 <<'PY'\n{body}PY\necho x > out.txt");
        let reading = read(&command, "/repo", &mut Budget::new(LIMIT));
        assert!(reading.unread.is_empty(), "{:?}", reading.unread);
        let body = "x = (1)\n".repeat(1_100);
        let command = format!("python3 <<PY\n{body}PY\necho x > out.txt");
        let reading = read(&command, "/repo", &mut Budget::new(LIMIT));
        assert!(reading.unread.is_empty(), "{:?}", reading.unread);
        assert_eq!(reading.writes.len(), 1);

        let unclosed = "(".repeat(1_100);
        let command = format!("cat <<'EOF'\n{unclosed}\nEOF");
        let reading = read(&command, "/repo", &mut Budget::new(LIMIT));
        assert!(
            reading.unread.is_empty(),
            "quoted delimiter expands nothing"
        );
    });
}
