//! The tests of the Python package `openai`.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[path = "../common/answers.rs"]
mod answers;
#[path = "../../../types/tests/core/logs.rs"]
mod logs;
mod test_exceptions;
mod test_openai_chat_client;
