//! Tests of the MongoDB package of Microsoft Agent Framework for Python. Each one keeps its name.
#![cfg(test)]

#[path = "../support/fixtures.rs"]
mod fixtures;
#[path = "../support/mod.rs"]
#[expect(
    dead_code,
    reason = "each test program uses another part of the support"
)]
mod support;
mod test_filters;
mod test_settings;
mod test_vector_store;
