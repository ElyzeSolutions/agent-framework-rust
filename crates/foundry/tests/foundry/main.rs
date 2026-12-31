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
#[path = "../common/embeddings.rs"]
#[expect(dead_code, reason = "the own tests use more of it")]
mod embeddings;
#[path = "../common/evals.rs"]
#[expect(dead_code, reason = "the own tests use more of it")]
mod evals;
#[path = "../common/foundry.rs"]
mod foundry;
#[path = "../common/memories.rs"]
#[expect(dead_code, reason = "the other tests use more of it")]
mod memories;
#[path = "../../../openai/tests/common/requests.rs"]
#[expect(dead_code, reason = "the tests of the crate openai use more of it")]
mod requests;
#[path = "../../../workflows/tests/common/evaluations.rs"]
mod scored;
mod test_foundry_agent;
mod test_foundry_chat_client;
mod test_foundry_embedding_client;
mod test_foundry_evals;
mod test_foundry_memory_provider;
mod test_oauth_helpers;
mod test_to_prompt_agent;
