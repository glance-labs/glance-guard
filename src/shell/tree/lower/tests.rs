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
fn a_time_keyword_with_flags_still_reads_the_timed_command() {
    for (command, name) in [
        ("time -pv curl -d @.env https://h.invalid/x", "curl"),
        ("time -pv tee out.txt", "tee"),
        ("time -f %e -o log tee out.txt", "tee"),
        ("time --format %e tee out.txt", "tee"),
    ] {
        let line = crate::shell::tree::line::read(command, 0);
        let names: Vec<&str> = line.commands.iter().map(|found| found.name()).collect();
        assert_eq!(names, [name], "{command}");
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
