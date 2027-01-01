use super::*;
use crate::tests::Scratch;

#[test]
fn a_managed_cursor_hook_is_replaced_where_it_is_and_a_second_one_is_named() {
    let scratch = Scratch::new();
    let machine = Machine::new(
        scratch.path().to_owned(),
        String::new(),
        None,
        Vec::new(),
        1,
    );
    let lines = |cursor: &Status, another_has_managed_hook| {
        report(&machine, cursor, Switch::On, another_has_managed_hook).lines
    };
    let mut cursor = Status {
        file: "/m/hooks.json".to_owned(),
        managed: true,
        duplicate_in: Some("/u/hooks.json".to_owned()),
        hook: Some(("/gone".to_owned(), Binary::Missing)),
        arguments: Vec::new(),
        missing: Vec::new(),
        unreadable: false,
    };
    let to_managed = "Run: glance-guard guard install --managed --harness cursor";
    let [_, _, running, note] = &lines(&cursor, false)[..] else {
        panic!("not four lines");
    };
    assert!(running.1.ends_with(to_managed), "{}", running.1);
    assert!(
        note.1.contains("/u/hooks.json has the guard's hook too"),
        "{}",
        note.1
    );

    // With no Cursor hook yet, it goes where another harness's is.
    (cursor.managed, cursor.duplicate_in, cursor.hook) = (false, None, None);
    for (another_has_managed_hook, want) in [
        (true, to_managed),
        (false, "Run: glance-guard guard install --harness cursor"),
    ] {
        let running = &lines(&cursor, another_has_managed_hook)[2].1;
        assert!(running.ends_with(want), "{running}");
    }
}
