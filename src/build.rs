//! Which commit this binary was built from, as the package's `build.rs` stamped it.

/// The default is a build nothing is known about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Build {
    /// Empty when unknown.
    pub(crate) commit: &'static str,
    /// Why its rules may not be the shipped ones. Empty when nothing says so.
    pub(crate) problem: &'static str,
}

impl Build {
    pub(crate) fn this() -> Self {
        Self {
            commit: env!("GLANCE_BUILD_COMMIT"),
            problem: env!("GLANCE_BUILD_PROBLEM"),
        }
    }

    pub(crate) fn name(&self) -> String {
        match (self.commit, self.problem) {
            ("", "") => "unknown commit".to_owned(),
            ("", problem) => format!("unknown commit, {problem}"),
            (commit, "") => commit.to_owned(),
            (commit, problem) => format!("{commit}, {problem}"),
        }
    }

    /// What to tell the owner when the rules may not be the shipped ones.
    pub(crate) fn notice(&self) -> Option<String> {
        (!self.problem.is_empty()).then(|| {
            format!(
                "This build of Glance guard may not have the rules of any release: {}. \
                 Shown once per session for each such build.",
                self.name()
            )
        })
    }
}

#[cfg(test)]
mod tests;
