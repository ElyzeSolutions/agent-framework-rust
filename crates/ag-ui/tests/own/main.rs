//! Tests that have no counterpart in the Python package.
#![cfg(test)]

mod a2ui;
mod client;
mod client_runs;
mod endpoint;
mod forced_arguments;
mod ids;
mod limits;
mod notes;
mod outside;
mod owner;
mod results;
mod runs;
#[path = "../ag_ui/support/mod.rs"]
#[expect(dead_code, unused_imports, reason = "the other tests use more of it")]
mod support;
mod trust;
mod turns;
mod workflows;
