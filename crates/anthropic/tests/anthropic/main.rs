//! The tests of the Python package `anthropic`.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[path = "../common/answers.rs"]
mod answers;
#[path = "../common/live.rs"]
mod live;
#[path = "../common/requests.rs"]
mod requests;
mod test_anthropic_client;
mod test_anthropic_provider_clients;
