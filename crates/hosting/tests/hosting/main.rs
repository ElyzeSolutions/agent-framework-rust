//! The tests of the Python package `hosting`.
#![cfg(test)]

mod test_state;
#[path = "../common/workflows.rs"]
#[expect(dead_code, reason = "other tests use more of it")]
mod workflows;
