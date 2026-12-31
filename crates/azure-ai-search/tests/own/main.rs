//! Tests that Python does not have.
#![cfg(test)]

#[path = "../support/mod.rs"]
#[expect(
    dead_code,
    reason = "each test program uses another part of the support"
)]
mod support;
mod test_conformance;
mod test_context;
mod test_store;
