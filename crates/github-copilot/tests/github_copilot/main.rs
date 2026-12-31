//! The tests of the Python package `github_copilot`.
#![cfg(test)]

#[path = "../common/mod.rs"]
#[expect(dead_code, reason = "the other tests use more of it")]
mod common;
mod test_github_copilot_agent;
