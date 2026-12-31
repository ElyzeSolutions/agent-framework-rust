//! The tests of the Python package `bedrock`.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[path = "../common/service.rs"]
mod service;
mod test_bedrock_client;
mod test_bedrock_embedding_client;
mod test_bedrock_settings;
mod test_bedrock_structured_output;
