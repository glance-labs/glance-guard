//! Looks for credentials in a folder by the names in it. It opens no file and
//! follows no link.

use super::{Project, credentials_kind, holds_credentials};
use crate::machine;
use std::collections::VecDeque;
use std::fs;
use std::time::Duration;

/// How many names one call may list, over all its folders. A home folder can hold
/// over a million, and its credentials are near the top.
pub(super) const MAX_NAMES: usize = 10_000;

/// A folder on a network drive can take seconds to list.
const MAX_TIME: Duration = Duration::from_secs(1);

impl Project<'_> {
    /// The path in `folder` of the first credentials file or folder, level by level.
    /// With `names`, it has to fit one of those. `None` also when a limit ends the search.
    pub(crate) fn credentials_in(
        &self,
        folder: &str,
        excludes: &[String],
        names: &[String],
    ) -> Option<String> {
        let until = self.machine.until(MAX_TIME);
        let mut subfolders = VecDeque::from([String::new()]);
        while let Some(subfolder) = subfolders.pop_front() {
            if machine::left(until).is_zero() {
                return None;
            }
            let entries = fs::read_dir(format!("{folder}/{subfolder}"));
            for entry in entries.into_iter().flatten().flatten() {
                self.names_left.set(self.names_left.get().checked_sub(1)?);
                let name = entry.file_name().to_string_lossy().into_owned();
                let path = format!("{subfolder}{name}");
                if excludes.iter().any(|pattern| excludes_path(pattern, &path)) {
                    continue;
                }
                let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
                // A folder named `.env` is a Python environment.
                let is_known = !is_folder || credentials_kind(&path) == "folder";
                let is_wanted = names.is_empty() || names.iter().any(|one| finds(one, &name));
                if is_known && is_wanted && holds_credentials(&format!("{folder}/{path}")) {
                    return Some(path);
                }
                // These hold thousands of names, and none is the owner's credentials.
                if is_folder && !matches!(name.as_str(), ".git" | "node_modules") {
                    subfolders.push_back(path + "/");
                }
            }
        }
        None
    }

    /// The first credentials file in `folder` whose name fits `pattern`.
    pub(crate) fn credentials_like(&self, folder: &str, pattern: &str) -> Option<String> {
        // `~/.ssh/../big` is no credentials folder.
        if !holds_credentials(&format!("{folder}/{pattern}")) {
            return None;
        }
        let mut entries = fs::read_dir(folder).ok()?.take(MAX_NAMES).flatten();
        entries.find_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            let fits = fits(pattern, &name) && holds_credentials(&format!("{folder}/{name}"));
            (fits && entry.path().is_file()).then_some(name)
        })
    }
}

/// Whether `--exclude pattern` leaves out `path`.
///
/// ponytail: reads a name, a path, `dir/*`, and one `*` in a name. Any other pattern
/// excludes nothing, at the cost of a false deny. Use a glob crate if real calls need more.
fn excludes_path(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim_start_matches("./").trim_matches('/');
    let pattern = pattern.strip_suffix("/*").unwrap_or(pattern);
    if pattern.contains('/') {
        // `tar` matches from the folder's own name, which `path` leaves out.
        return format!("/{path}").ends_with(&format!("/{pattern}"))
            || pattern.ends_with(&format!("/{path}"));
    }
    let name = path.rsplit('/').next().unwrap_or_default();
    fits(pattern, name)
}

/// Whether `find -name pattern` finds `name`.
///
/// ponytail: reads one `*`, or one at each end. Any other pattern finds nothing, at the
/// cost of a missed file. Use a glob crate if real calls need more.
fn finds(pattern: &str, name: &str) -> bool {
    let middle = pattern.strip_prefix('*').and_then(|p| p.strip_suffix('*'));
    fits(pattern, name) || middle.is_some_and(|middle| name.contains(middle))
}

/// Whether `name` fits `pattern`, which can have one `*`.
fn fits(pattern: &str, name: &str) -> bool {
    match pattern.split_once('*') {
        Some((start, end)) => {
            name.len() >= start.len() + end.len() && name.starts_with(start) && name.ends_with(end)
        }
        None => name == pattern,
    }
}

#[cfg(test)]
mod tests;
