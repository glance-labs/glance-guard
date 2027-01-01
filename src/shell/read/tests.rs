use super::*;

fn script_within(command: &str, chars: usize) -> Script {
    let limit = Size {
        chars,
        substitutions: 4_096,
    };
    read(command, "/repo", limit)
}

fn script(command: &str) -> Script {
    script_within(command, 262_144)
}

/// Each target as `name reader directories`.
fn shown(targets: &[Target]) -> Vec<String> {
    let show = |target: &Target| {
        let known = target.dirs.known.iter().map(Word::render);
        let visited = target.dirs.visited.then(|| "visited".to_owned());
        let dirs: Vec<String> = known.chain(visited).collect();
        let word = target.can_be.iter().map(Word::render).collect::<Vec<_>>();
        format!("{} {:?} {}", word.join("|"), target.seen_by, dirs.join("|"))
    };
    targets.iter().map(show).collect()
}

#[test]
fn a_target_of_the_scan_lands_where_the_tree_has_it() {
    let writes = |command: &str| shown(&script(command).writes);
    assert_eq!(
        writes("cd b && tee a"),
        ["a Both /repo/b", "a Tree /repo/b"]
    );
    assert_eq!(
        writes("tee a; cd b && tee a"),
        ["a Both /repo|/repo/b", "a Tree /repo", "a Tree /repo/b"]
    );
    assert_eq!(writes("F=x; tee $F"), ["$F Both /repo", "x Tree /repo"]);
}

/// One `a` is a write the tree placed, the other is in a string that only the
/// scan reads, so neither directory can be ruled out.
#[test]
fn a_write_in_a_string_does_not_borrow_the_directory_of_another() {
    let command = "cd b && tee a; python3 -c \"os.system('echo x > a')\"";
    let writes = shown(&script(command).writes);
    assert!(writes.contains(&"a Both visited".to_owned()), "{writes:?}");
    // A longer name that only holds it is another file.
    let writes = shown(&script("cd b && tee a; ls ./a.txt").writes);
    assert_eq!(writes[0], "a Both /repo/b");
}

/// `$F` holds a character no path word has, so it is placed by its text alone.
#[test]
fn a_name_with_a_character_no_path_has_is_placed_like_any_other() {
    let command = "F=x; cd b && tee $F; python3 -c \"os.system('echo x > $F')\"";
    let writes = shown(&script(command).writes);
    assert!(writes.contains(&"$F Both visited".to_owned()), "{writes:?}");
    let writes = shown(&script("F=x; cd b && tee $F; ls ./$F.txt").writes);
    assert_eq!(writes[0], "$F Both /repo/b");
}

#[test]
fn a_write_only_the_scan_sees_is_marked() {
    let writes = shown(&script("python3 -c \"os.system('echo x > a')\"").writes);
    assert_eq!(writes, ["a') Scan visited"]);
}

#[test]
fn a_line_counts_its_own_targets_and_not_those_nested_in_it() {
    let own = |command: &str| script(command).own_targets;
    assert_eq!(
        own("echo a >x 2>&1; (rm x); if true; then tee x; fi"),
        ["x"; 3]
    );
    assert_eq!(
        own("{ echo a >> x; }; sudo -u me rm y; ls >z"),
        ["x", "y", "z"]
    );
    assert_eq!(own("bash -c 'echo a > x'"), [""; 0]);
    assert_eq!(script("bash -c 'echo a > x'").nested[0].own_targets, ["x"]);
}

#[test]
fn lines_are_read_three_levels_down() {
    let mut script = script("eval eval eval eval eval rm a");
    let mut levels = 0;
    while let Some(next) = script.nested.pop() {
        levels += 1;
        script = next;
    }
    assert_eq!((levels, &*script.text), (3, "eval eval rm a"));
}

#[test]
fn one_budget_covers_every_line_and_the_rest_is_reported() {
    let command = "ls $(echo a) $(echo b) $(echo c)";
    let whole = script_within(command, 500);
    assert_eq!(whole.nested.len(), 3);
    assert!(whole.nested.iter().all(|line| line.unread.is_empty()));
    // Enough for the command and its first line, and not for the second.
    let cut = script_within(command, command.len() + 8);
    let unread: Vec<&str> = cut
        .nested
        .iter()
        .flat_map(|line| &line.unread)
        .map(|u| &*u.why)
        .collect();
    assert_eq!(
        unread,
        [
            "the command is too large to parse safely",
            "the command nests more than the guard can read",
        ]
    );
    assert!(
        cut.nested
            .iter()
            .flat_map(|line| &line.unread)
            .all(|u| u.evaluates)
    );
}

/// Each of these turns quadratic when a reader starts over at every repeat.
#[test]
fn repeated_heredocs_and_openers_hide_nothing_before_them() {
    for command in [
        format!(": {}{}", "<<x ".repeat(5_000), "$()".repeat(4_000)),
        format!("{}{}", ">b ".repeat(4_000), "()".repeat(900)),
        "$(cat <<x\na\nx\n)".repeat(1_000),
        "bash -c '<<x\n".repeat(2_000),
        "\"$(".repeat(8_000),
        "$((".repeat(8_000),
        "<<x\n".repeat(6_000),
        "a[".repeat(13_000),
        "`".repeat(26_000),
    ] {
        let found = script(&format!("rm a\n{command}"));
        assert_eq!(found.deletes[0].raw, "a", "{}", &command[..20]);
    }
}

#[test]
fn a_redirect_hides_nothing_the_command_does() {
    let script = script(">f pkill a; >f python3 -c 'b'; >f tee c; >f rm d");
    assert_eq!(
        (&*script.kills, &*script.inline_code),
        (&["a".to_owned()][..], &["b".to_owned()][..])
    );
    assert_eq!(script.own_targets, ["f", "f", "f", "c", "f", "d"]);
    assert_eq!(script.deletes[0].raw, "d");
}
