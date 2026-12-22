//! Glance guard: checks each tool call an AI coding agent makes before it runs.

mod adapter;
mod call;
mod case;
mod cli;
mod config;
mod consequential;
mod core;
mod detectors;
mod hook;
mod install;
mod judge;
mod machine;
mod network;
mod outbound;
mod project;
mod reason;
mod sanitize;
mod shell;
mod surface;
mod text;

#[cfg(test)]
mod tests;

/// The tag and commit this binary was built from, as `build.rs` found them.
const BUILD: &str = env!("GLANCE_BUILD");

pub use cli::run;
