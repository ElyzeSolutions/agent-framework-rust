//! The tests of the Python package `azure-cosmos-memory`.
#![cfg(test)]

mod recorder;
#[path = "../support/mod.rs"]
#[expect(dead_code, reason = "each test program uses another part of the fake")]
mod support;
mod test_context_provider;
