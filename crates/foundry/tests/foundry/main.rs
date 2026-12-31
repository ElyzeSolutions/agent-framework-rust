//! The tests of the Python package `foundry`.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[path = "../common/agents.rs"]
mod agents;
#[path = "../../../openai/tests/common/answers.rs"]
#[expect(dead_code, reason = "the tests of the crate openai use more of it")]
mod answers;
mod consents;
#[path = "../common/foundry.rs"]
mod foundry;
#[path = "../../../openai/tests/common/requests.rs"]
#[expect(dead_code, reason = "the tests of the crate openai use more of it")]
mod requests;
mod test_foundry_agent;
mod test_foundry_chat_client;
