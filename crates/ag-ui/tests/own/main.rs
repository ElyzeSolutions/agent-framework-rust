//! Tests that have no counterpart in the Python package.
#![cfg(test)]

mod client;
mod client_runs;
mod forced_arguments;
mod ids;
mod outside;
#[path = "../ag_ui/support/mod.rs"]
#[expect(dead_code, unused_imports, reason = "the other tests use more of it")]
mod support;
mod trust;
