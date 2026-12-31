//! Tests that Python does not have.
#![cfg(test)]

#[path = "../support/fixtures.rs"]
#[expect(
    dead_code,
    reason = "each test program uses another part of the fixtures"
)]
mod fixtures;
#[path = "../../../mongodb/tests/support/mod.rs"]
#[expect(
    dead_code,
    reason = "each test program uses another part of the support"
)]
mod support;
mod test_conformance;
mod test_store;
