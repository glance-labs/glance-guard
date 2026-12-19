use super::*;
use crate::project::tests::machine;
use crate::tests::Scratch;
use std::path::Path;

#[test]
fn the_guard_is_on_until_the_owner_switches_it() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let mut project = Project::new(&machine, scratch.path());
    assert_eq!(project.switch(), Switch::On);

    let until_ms = machine.now_ms + 1;
    project
        .set_switch(Switch::Paused { until_ms })
        .expect("a pause");
    assert_eq!(project.switch(), Switch::Paused { until_ms });
    project.set_switch(Switch::Disabled).expect("disabled");
    assert_eq!(project.switch(), Switch::Disabled);
    project.set_switch(Switch::On).expect("on");
    assert_eq!(project.switch(), Switch::On);
    assert!(!Path::new(&project.switch_file()).exists());
    project.set_switch(Switch::On).expect("on twice");
}

#[test]
fn a_pause_that_has_run_out_reads_as_on() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let mut project = Project::new(&machine, scratch.path());
    let until_ms = machine.now_ms;
    project
        .set_switch(Switch::Paused { until_ms })
        .expect("a pause");
    assert_eq!(project.switch(), Switch::On);
}

#[test]
fn a_file_that_cannot_be_read_leaves_the_guard_on() {
    let scratch = Scratch::new();
    let machine = machine(&scratch);
    let project = Project::new(&machine, scratch.path());
    std::fs::create_dir_all(&machine.glance_home).expect("a directory");
    for body in [
        "{",
        "null",
        r#"{"disabled": "yes"}"#,
        r#"{"disabled": 1}"#,
        r#"{"paused_until": "later"}"#,
    ] {
        std::fs::write(project.switch_file(), body).expect("a file");
        assert_eq!(project.switch(), Switch::On, "{body}");
    }
}
