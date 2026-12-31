//! Tests that Python does not have.
#![cfg(test)]

#[path = "../support/records.rs"]
#[expect(
    dead_code,
    reason = "each test program uses another part of the records"
)]
mod records;
#[path = "../support/mod.rs"]
#[expect(
    dead_code,
    reason = "each test program uses another part of the support"
)]
mod support;
mod test_conformance;
mod test_connection;
mod test_context;
mod test_filters;
mod test_history;
mod test_store;
mod test_sweep;
