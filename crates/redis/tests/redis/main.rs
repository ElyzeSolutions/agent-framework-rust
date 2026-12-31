//! Tests of the Redis package of Microsoft Agent Framework for Python. Each one keeps its name.
#![cfg(test)]

#[path = "../support/records.rs"]
mod records;
#[path = "../support/mod.rs"]
#[expect(
    dead_code,
    reason = "each test program uses another part of the support"
)]
mod support;
mod test_context_provider_edges;
mod test_context_provider_sdk;
mod test_providers;
mod test_vector_settings;
mod test_vector_store;
