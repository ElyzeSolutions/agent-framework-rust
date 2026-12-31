//! The tests of the Python package `azure-cosmos`.
#![cfg(test)]

mod account;
#[path = "../support/mod.rs"]
#[expect(dead_code, reason = "each test program uses another part of the fake")]
mod support;
mod test_cosmos_checkpoint_storage;
mod test_cosmos_history_provider;
#[cfg(feature = "vectors")]
mod test_vector_store;
