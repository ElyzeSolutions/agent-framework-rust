//! Tests of the Azure AI Search package of Microsoft Agent Framework for Python. Each one keeps its name.
#![cfg(test)]

#[path = "../support/mod.rs"]
#[expect(
    dead_code,
    reason = "each test program uses another part of the support"
)]
mod support;
mod test_aisearch_context_provider;
mod test_vector_store;
