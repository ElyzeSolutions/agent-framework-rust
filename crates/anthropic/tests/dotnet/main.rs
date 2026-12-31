//! The tests of .NET that no Python test covers.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

mod anthropic_beta_service_extensions_tests;
mod anthropic_client_extensions_tests;
mod feature_usage_activation_tests;
#[path = "../common/requests.rs"]
#[expect(dead_code, reason = "the tests of Python use more of it")]
mod requests;
