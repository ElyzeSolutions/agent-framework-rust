//! The tests of the Python package `gemini`.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[path = "../../../types/tests/core/logs.rs"]
mod logs;
#[path = "../common/service.rs"]
mod service;
mod test_gemini_client;
mod test_gemini_embedding_client;
