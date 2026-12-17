use super::*;

// These make links and write Unix paths.
#[cfg(unix)]
mod answers;
#[cfg(unix)]
mod self_protection;

/// The lines of the log `name` of every project in `state`, with their times set to 0.
#[cfg(unix)]
fn logs(state: &str, name: &str) -> Vec<serde_json::Value> {
    let projects = std::fs::read_dir(state).into_iter().flatten();
    let logs = projects.filter_map(|project| {
        let log = project.expect("an entry").path().join(name);
        std::fs::read_to_string(log).ok()
    });
    let timeless = |line: &str| {
        let mut line: serde_json::Value = serde_json::from_str(line).expect("JSON");
        for time in ["ts", "elapsed_ms"] {
            if line.get(time).is_some() {
                line[time] = 0.into();
            }
        }
        line
    };
    logs.collect::<String>().lines().map(timeless).collect()
}

#[test]
fn a_time_limit_that_is_not_a_positive_number_is_the_default() {
    let ms = |setting| time_limit(setting).as_millis();
    assert_eq!(ms(Some("250")), 250);
    assert_eq!(ms(Some("6e4")), 60_000);
    for typo in [
        None,
        Some(""),
        Some("8s"),
        Some("0"),
        Some("-1"),
        Some("inf"),
    ] {
        assert_eq!(ms(typo), 8000, "{typo:?}");
    }
}
