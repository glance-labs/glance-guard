#![cfg(unix)]

use crate::call::CallKind;
use crate::tests::World;
use serde_json::json;

/// D2 and the check for a write outside the project must judge the same place,
/// even when a link moves while the call is checked.
#[test]
fn a_path_keeps_its_first_answer_for_the_whole_call() {
    let world = World::new(&[]);
    let link = format!("{}/link", world.project());
    std::os::unix::fs::symlink("/tmp", &link).expect("a link");
    let write = (CallKind::FileWrite, "Write");
    let [first, second] = world.check(write, json!({}), json!({}), |case| {
        let first = case.resolve("link/x", &case.call.cwd);
        std::fs::remove_file(&link).expect("the link goes");
        [first, case.resolve("link/x", &case.call.cwd)]
    });
    assert_eq!(first, second);
    assert_ne!(first.as_deref(), Ok(&*format!("{link}/x")));
}
