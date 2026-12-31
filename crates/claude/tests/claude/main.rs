//! The tests of the Python package `claude`.
#![cfg(test)]

#[path = "../common/fake.rs"]
#[expect(dead_code, reason = "the other tests use more of it")]
mod fake;
mod test_claude_agent;
