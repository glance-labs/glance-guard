use super::*;

#[test]
fn only_a_build_with_a_problem_has_a_notice() {
    let build = |commit, problem| Build { commit, problem };
    for (build, name, has_notice) in [
        (build("", ""), "unknown commit", false),
        (build("abc", ""), "abc", false),
        (
            build("abc", "not merged to main"),
            "abc, not merged to main",
            true,
        ),
    ] {
        assert_eq!(build.name(), name);
        let notice = build.notice();
        assert_eq!(notice.is_some(), has_notice, "{name}");
        assert!(notice.is_none_or(|notice| notice.contains(name)));
    }
}
