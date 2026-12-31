//! The tests of the Python package `ollama`.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[path = "../common/service.rs"]
mod service;
mod test_ollama_chat_client;
mod test_ollama_embedding_client;
