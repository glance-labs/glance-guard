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
            "time -pv tee .claude/settings.json",
            "tee .claude/settings.json",
        ),
        (
            "time -f %e -o log tee .claude/settings.json",
            "tee .claude/settings.json",
        ),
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
        ("time --format %e tee AGENTS.md", "tee AGENTS.md"),
        ("time --output=log tee AGENTS.md", "tee AGENTS.md"),
        ("time -f%e -olog tee AGENTS.md", "tee AGENTS.md"),
        ("time -a -q -v tee AGENTS.md", "tee AGENTS.md"),
        ("time -p -v tee AGENTS.md", "tee AGENTS.md"),
        ("time -- tee AGENTS.md", "tee AGENTS.md"),
        ("time -pv ! tee AGENTS.md", "tee AGENTS.md"),
        (
            "time > out.txt -pv tee AGENTS.md",
            "> out.txt tee AGENTS.md",
        ),
        (
            "time -pv > out.txt tee AGENTS.md",
            "> out.txt tee AGENTS.md",
        ),
        ("time -pv tee AGENTS.md | cat", "tee AGENTS.md | cat"),
        (
            "time -pv A=1 tee .claude/settings.json",
            "A=1 tee .claude/settings.json",
        ),
    ] {
        let reading = read(timed, "/repo", &mut Budget::new(LIMIT));
        let plain = read(untimed, "/repo", &mut Budget::new(LIMIT));
        let targets = |reading: &crate::shell::tree::Reading| {
            let texts = |found: &[crate::shell::tree::Found]| {
                found
                    .iter()
                    .map(|found| found.text.clone())
                    .collect::<Vec<_>>()
            };
            (texts(&reading.writes), texts(&reading.deletes))
        };
        assert!(
            !plain.writes.is_empty() || !plain.deletes.is_empty(),
            "{untimed}"
        );
        assert_eq!(targets(&reading), targets(&plain), "{timed}");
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
