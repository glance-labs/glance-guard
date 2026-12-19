#[cfg(unix)]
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
