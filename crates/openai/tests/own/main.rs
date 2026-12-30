//! Tests that the Python version does not have.
#![cfg(test)]
#![expect(
    clippy::needless_pass_by_value,
    reason = "helpers take the result of `json!`, and a reference at each call says nothing"
)]

#[expect(
    dead_code,
    reason = "the tests of the Python package use the rest of these helpers"
)]
#[path = "../common/answers.rs"]
mod answers;
mod response;
