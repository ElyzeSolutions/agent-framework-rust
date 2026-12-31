//! Tests that the Python version does not have.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[path = "../common/agents.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod agents;
#[path = "../../../openai/tests/common/answers.rs"]
#[expect(dead_code, reason = "the tests of the crate openai use more of it")]
mod answers;
mod binding;
mod confirmed_calls;
mod connection;
mod consent;
mod definition;
mod embedding;
#[path = "../common/embeddings.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod embeddings;
mod evals;
mod files;
#[path = "../common/foundry.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod foundry;
#[path = "../common/memories.rs"]
mod memories;
mod memory;
mod one_run;
mod reasoning;
#[path = "../../../openai/tests/common/requests.rs"]
#[expect(dead_code, reason = "the tests of the crate openai use more of it")]
mod requests;
#[path = "../common/evals.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod runs;
#[path = "../common/stores.rs"]
mod stores;
mod toolbox;
mod tools;
mod trust;
