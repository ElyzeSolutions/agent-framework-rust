//! The tests of the Python package `openai`.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[path = "../common/answers.rs"]
mod answers;
#[path = "../common/completions.rs"]
mod completions;
#[path = "../common/embeddings.rs"]
mod embeddings;
#[path = "../../../types/tests/core/logs.rs"]
mod logs;
#[path = "../common/requests.rs"]
mod requests;
mod test_exceptions;
mod test_injected_client_model;
mod test_openai_chat_client;
mod test_openai_chat_client_azure;
mod test_openai_chat_completion_client;
mod test_openai_chat_completion_client_azure;
mod test_openai_chat_completion_client_base;
mod test_openai_embedding_client;
mod test_openai_embedding_client_azure;
mod test_openai_shared;
