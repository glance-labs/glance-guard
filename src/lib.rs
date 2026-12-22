//! Glance guard: checks each tool call an AI coding agent makes before it runs.

mod adapter;
mod build;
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

pub use cli::run;
